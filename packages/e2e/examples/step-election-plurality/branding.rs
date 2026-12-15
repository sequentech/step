// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Optional original P8 branding and ordinary layout stories, through the real browser.
use super::*;
use std::io::Write;

#[derive(Clone, Copy)]
struct Case {
    id: &'static str,
    title: &'static str,
    fields: &'static str,
}

const CASES: [Case; 9] = [
    Case {id:"branding-event-logo", title:"The voting portal header shows the event's own logo", fields:r#"{"logo_url":"https://example.invalid/robot/event-logo.png","platform_branding_policy":"show"}"#},
    Case {id:"branding-platform-logo", title:"Without an event logo the voting portal header shows the platform logo and version", fields:r#"{"logo_url":null,"platform_branding_policy":"show"}"#},
    Case {id:"branding-blank-logo", title:"With platform branding hidden the voting portal header shows a blank logo and no version", fields:r#"{"logo_url":null,"platform_branding_policy":"hide"}"#},
    Case {id:"branding-page-title", title:"The voting portal browser tab shows the event's page title", fields:r#"{"page_title":"Robot Council Vote 2026"}"#},
    Case {id:"branding-event-icon", title:"The voting portal browser tab shows the event's icon", fields:r#"{"favicon_url":"https://example.invalid/robot/event-icon.png"}"#},
    Case {id:"branding-platform-icon", title:"Without an event icon the voting portal browser tab shows the platform icon", fields:r#"{"favicon_url":null,"platform_branding_policy":"show"}"#},
    Case {id:"branding-blank-icon", title:"With platform branding hidden and no event icon the voting portal browser tab shows no icon", fields:r#"{"favicon_url":null,"platform_branding_policy":"hide"}"#},
    Case {id:"branding-event-css", title:"The event's style sheet changes how the voting portal shows candidate names", fields:r#"{"css":".candidate-title { letter-spacing: 7px; }"}"#},
    Case {id:"branding-default-css", title:"Without a style sheet the voting portal shows candidate names with the portal's default spacing", fields:r#"{"css":""}"#},
];
const LAYOUT_CASES: [Case; 50] = [
    Case { id: "K1a", title: "K1a With the kiosk channel offered, a voter signing in at the kiosk entry casts and the ballot is stored as kiosk", fields: r#"{}"# },
    Case { id: "K1b", title: "K1b With the kiosk channel withheld, the same kiosk sign-in lists the election as Closed with no vote button, so the portal offers no way to cast and nothing is stored", fields: r#"{}"# },
    Case { id: "P11a", title: "P11a A custom election order lists City council before School board", fields: r#"{}"# },
    Case { id: "P11b", title: "P11b Swapping the custom order lists School board before City council", fields: r#"{}"# },

    Case { id: "P1a", title: "P1a Two contests with the same page name share the first voting page", fields: r#"{}"# },
    Case { id: "P1b", title: "P1b Two contests with different page names get a voting page each", fields: r#"{}"# },
    Case { id: "P20a", title: "P20a A custom contest order reviews Council seats before Board seats", fields: r#"{"contests_order":"custom"}"# },
    Case { id: "P20b", title: "P20b An alphabetical contest order reviews Board seats before Council seats", fields: r#"{"contests_order":"alphabetical"}"# },
    Case { id: "P20c", title: "P20c A random contest order reviews both contests; only the set is asserted, the review does not shuffle", fields: r#"{"contests_order":"random"}"# },

    Case { id: "P2a", title: "P2a The explicit invalid option placed at the top is listed above the candidates", fields: r#"{}"# },
    Case { id: "P2b", title: "P2b The explicit invalid option placed at the bottom is listed below the candidates", fields: r#"{}"# },
    Case { id: "S1a", title: "S1a On a phone, slate candidate lists start collapsed when the election asks for it", fields: r#"{}"# },
    Case { id: "S1b", title: "S1b On a phone, slate candidate lists start expanded when the election asks for it", fields: r#"{}"# },
    Case { id: "S2", title: "S2 In a French-default election an English reader sees each slate card's id and its English name, or its French name when it has no English one", fields: r#"{}"# },

    Case {
        id: "P3a",
        title: "P3a The start screen is titled with the election's name",
        fields: r#"{"start_screen_title_policy":"election"}"#,
    },
    Case {
        id: "P3b",
        title: "P3b The start screen is titled with the event's name",
        fields: r#"{"start_screen_title_policy":"election-event"}"#,
    },
    Case {
        id: "P4a",
        title: "P4a A mandatory declaration holds Start Voting until it is ticked",
        fields: r#"{"security_confirmation_policy":"mandatory"}"#,
    },
    Case {
        id: "P4b",
        title: "P4b Without a declaration Start Voting is available at once",
        fields: r#"{"security_confirmation_policy":"none"}"#,
    },
    Case {
        id: "P5a",
        title: "P5a Back on the voting screen returns to the start screen",
        fields: r#"{"voting_screen_back_policy":"start-screen"}"#,
    },
    Case {
        id: "P5b",
        title: "P5b Back on the voting screen returns to the election list",
        fields: r#"{"voting_screen_back_policy":"election-selection-screen"}"#,
    },
    Case {
        id: "P6a",
        title: "P6a Lists that cannot collapse show their candidates without a toggle",
        fields: r#"{"collapsible_lists":"disabled"}"#,
    },
    Case {
        id: "P6b",
        title: "P6b Collapsible lists that start expanded show their candidates",
        fields: r#"{"collapsible_lists":"enabled-expanded"}"#,
    },
    Case {
        id: "P6c",
        title: "P6c Collapsible lists that start collapsed hide their candidates until expanded",
        fields: r#"{"collapsible_lists":"enabled-collapsed"}"#,
    },
    Case {
        id: "P7a",
        title: "P7a Lists and candidates both checkable: the list has a checkbox of its own",
        fields: r#"{"enable_checkable_lists":"allow-selecting-candidates-and-lists"}"#,
    },
    Case {
        id: "P7b",
        title: "P7b Only candidates checkable: the list has no checkbox of its own",
        fields: r#"{"enable_checkable_lists":"allow-selecting-candidates"}"#,
    },
    Case {
        id: "P9a",
        title: "P9a Descriptions in English come from the election's and contest's English texts",
        fields: r#"{}"#,
    },
    Case {
        id: "P9b",
        title: "P9b Descriptions in French come from the election's and contest's French texts",
        fields: r#"{}"#,
    },
    Case {
        id: "P9c",
        title:
            "P9c Without translated text the start screen shows the election's plain description",
        fields: r#"{}"#,
    },
    Case {
        id: "P10a",
        title:
            "P10a Candidate lists and subtypes are headed and ordered as the contest presents them",
        fields: r#"{}"#,
    },
    Case {
        id: "P10b",
        title: "P10b Reversing the lists' sort order reverses their headings and nothing else",
        fields: r#"{}"#,
    },
    Case {
        id: "P12a",
        title: "P12a Without an English translation the contest shows its plain description",
        fields: r#"{}"#,
    },
    Case {
        id: "P12b",
        title: "P12b Without any description the contest shows none",
        fields: r#"{}"#,
    },
    Case {
        id: "P13a",
        title: "P13a Round checkbox icons mark every candidate with a circle",
        fields: r#"{"candidates_icon_checkbox_policy":"round-checkbox"}"#,
    },
    Case {
        id: "P13b",
        title: "P13b Square checkbox icons mark every candidate with a box",
        fields: r#"{"candidates_icon_checkbox_policy":"square-checkbox"}"#,
    },
    Case {
        id: "P14a",
        title: "P14a Two columns lay the candidates out in two columns on a wide screen",
        fields: r#"{"columns":2}"#,
    },
    Case {
        id: "P14b",
        title: "P14b One column lays the candidates out in one column",
        fields: r#"{"columns":1}"#,
    },
    Case { id: "P15a", title: "P15a Subtypes are headed in their configured order", fields: r#"{}"# },
    Case { id: "P15b", title: "P15b Swapping the subtypes' sort order swaps their headings", fields: r#"{}"# },
    Case { id: "P16a", title: "P16a Unshuffled lists keep their configured order on every visit", fields: r#"{"shuffle_categories":false}"# },
    Case { id: "P16b", title: "P16b Shuffled lists keep their set but not their order across visits", fields: r#"{"shuffle_categories":true}"# },
    Case { id: "P17a", title: "P17a An election defaulting to French describes itself in French to an English reader", fields: r#"{}"# },
    Case { id: "P17b", title: "P17b An election defaulting to English falls back to its plain description", fields: r#"{}"# },
    Case { id: "P18a", title: "P18a One selection per type: two north candidates decode with the per-type error", fields: r#"{"under_vote_policy":"allowed","max_selections_per_type":1}"# },
    Case { id: "P18b", title: "P18b No per-type limit: the same two north candidates decode without an error", fields: r#"{"under_vote_policy":"allowed"}"# },
    Case { id: "P19a", title: "P19a Radio selection: marking Bob after Alice replaces her", fields: r#"{"over_vote_policy":"allowed-with-msg","candidates_selection_policy":"radio"}"# },
    Case { id: "P19b", title: "P19b Cumulative selection: marking Bob after Alice keeps both", fields: r#"{"over_vote_policy":"allowed-with-msg","candidates_selection_policy":"cumulative"}"# },
    Case { id: "P21a", title: "P21a A list named for shuffling shows its candidates in changing orders", fields: r#"{"candidates_order":"custom","shuffle_categories":false,"shuffle_category_list":["north"]}"# },
    Case { id: "P21b", title: "P21b A list not named for shuffling keeps one candidate order", fields: r#"{"candidates_order":"custom","shuffle_categories":false,"shuffle_category_list":[]}"# },
    Case { id: "P22a", title: "P22a The ballot heads a candidate list and a subtype with their keys, not their configured names", fields: r#"{}"# },
    Case { id: "P22b", title: "P22b Lists and subtypes configured without names are headed with the same keys", fields: r#"{}"# },
];

#[rustfmt::skip]
const BEHAVIOUR: [Case;15]=[
    Case {id:"BB1a",title:"BB1a Allowed blank vote: an empty contest reaches the review with no note", fields:r#"{"blank_vote_policy": "allowed"}"#},
    Case {id:"BB1b",title:"BB1b Warned blank vote: an empty contest is warned about at Next and noted on the review", fields:r#"{"blank_vote_policy": "warn"}"#},
    Case {id:"BB1c",title:"BB1c Blank vote noted only in review: no dialog at Next, the review notes the empty contest", fields:r#"{"blank_vote_policy": "warn-only-in-review"}"#},
    Case {id:"BB1d",title:"BB1d Refused blank vote: an empty contest is refused at Next until the voter marks someone", fields:r#"{"blank_vote_policy": "not-allowed"}"#},
    Case {id:"BB2a",title:"BB2a Allowed invalid vote: the explicit invalid mark and Alice both stay marked and decode as explicitly invalid", fields:r#"{"invalid_vote_policy": "allowed"}"#},
    Case {id:"BB2b",title:"BB2b Exclusive explicit invalid vote: the same clicks leave only Alice, decoded as a valid vote", fields:r#"{"invalid_vote_policy": "allowed-with-exclusive-explicit"}"#},
    Case {id:"BB2c",title:"BB2c Warned invalid vote: the explicit invalid mark alone reaches the review, as under allowed", fields:r#"{"invalid_vote_policy": "warn"}"#},
    Case {id:"BB2d",title:"BB2d Invalid vote alerted: the explicit invalid mark alone is warned about and noted on the review", fields:r#"{"invalid_vote_policy": "warn-invalid-implicit-and-explicit"}"#},
    Case {id:"BB2e",title:"BB2e Refused invalid vote: the explicit invalid mark is refused at Next until the voter replaces it", fields:r#"{"invalid_vote_policy": "not-allowed"}"#},
    Case {id:"BB2f",title:"BB2f Allowed invalid vote: a second mark in a one-seat contest reaches the review with no dialog", fields:r#"{"invalid_vote_policy": "allowed"}"#},
    Case {id:"BB2g",title:"BB2g Warned invalid vote: the same second mark is warned about at Next", fields:r#"{"invalid_vote_policy": "warn"}"#},
    Case {id:"BB5a",title:"BB5a Duplicated ranks allowed with a warning: Alice and Bob both first are warned about and kept", fields:r#"{"duplicated_rank_policy": "allowed-warn-and-dialog", "preference_gaps_policy": "allowed-warn-and-dialog"}"#},
    Case {id:"BB5b",title:"BB5b Duplicated ranks refused: Alice and Bob both first are refused at Next until Bob is second", fields:r#"{"duplicated_rank_policy": "not-allowed-warn-and-dialog", "preference_gaps_policy": "allowed-warn-and-dialog"}"#},
    Case {id:"BB5c",title:"BB5c Preference gaps allowed with a warning: Alice first and Bob third are warned about and kept", fields:r#"{"duplicated_rank_policy": "allowed-warn-and-dialog", "preference_gaps_policy": "allowed-warn-and-dialog"}"#},
    Case {id:"BB5d",title:"BB5d Preference gaps refused: Alice first and Bob third are refused at Next until Bob is second", fields:r#"{"duplicated_rank_policy": "allowed-warn-and-dialog", "preference_gaps_policy": "not-allowed-warn-and-dialog"}"#},
];
#[derive(Clone, Copy)]
pub(super) enum Pack {
    Behaviour,
    Branding,
    Layout,
}

impl Pack {
    fn cases(self) -> &'static [Case] {
        match self {
            Self::Behaviour => &BEHAVIOUR,
            Self::Branding => &CASES,
            Self::Layout => &LAYOUT_CASES,
        }
    }

    fn guard(self) -> &'static str {
        match self {
            Self::Behaviour => "STEP_E2E_NATIVE_BEHAVIOUR",
            Self::Branding => "STEP_E2E_NATIVE_BRANDING",
            Self::Layout => "STEP_E2E_NATIVE_LAYOUT",
        }
    }

    fn observation(self) -> &'static str {
        match self {
            Self::Branding => "Read the exact branding from the live Voting Portal and challenge Alice",
            Self::Behaviour => "Check the ballot policy, dialog and review in the Voting Portal",
Self::Layout => "Verify this case’s exact layout behavior in the live Voting Portal and challenge the selection",
        }
    }
}

const STEPS: [&str; 3] = [
    "Import and publish the synthetic council ballot",
    "Read the live Voting Portal",
    "Verify the opened ballot selects the intended candidate and no vote was stored",
];

fn is_contest_control(id: &str) -> bool {
    ["P6", "P7", "P10", "P13", "P14", "P16", "P18", "P19", "P21"]
        .iter()
        .any(|prefix| id.starts_with(*prefix))
}

fn configure_layout(doc: &mut Value, id: &str) -> Result<()> {
    if id == "P3b" {
        doc["election_event"]["presentation"]["i18n"]["en"]["name"] = "Spring council vote".into();
    }
    if id.starts_with("P6") || id.starts_with("P7") {
        for candidate in doc["candidates"]
            .as_array_mut()
            .context("Missing list candidates")?
        {
            candidate["type"] = "council-list".into();
        }
    }
    if matches!(id, "P9a" | "P9b") {
        let election = &mut doc["elections"][0]["presentation"]["i18n"];
        election["en"]["description"] = "Choose the city council.".into();
        election["fr"]["description"] = "Choisissez le conseil municipal.".into();
        let contest = &mut doc["contests"][0]["presentation"]["i18n"];
        contest["en"]["description"] = "Choose one councillor.".into();
        contest["fr"]["description"] = "Choisissez un conseiller.".into();
    } else if id == "P9c" {
        doc["elections"][0]["description"] = "The council meets monthly.".into();
        doc["elections"][0]["presentation"]["i18n"]["en"]["description"] = "".into();
    }
    if matches!(id, "P10a" | "P10b") {
        let candidates = doc["candidates"]
            .as_array_mut()
            .context("Missing list candidates")?;
        ensure!(candidates.len() == 3);
        candidates[0]["type"] = "north".into();
        candidates[0]["presentation"]["subtype"] = "incumbent".into();
        candidates[1]["type"] = "north".into();
        candidates[2]["type"] = "south".into();
        let north = u8::from(id == "P10b");
        doc["contests"][0]["presentation"]["types_presentation"] = json!({
            "north":{"name_i18n":{"en":"North ward"},"sort_order":north,
                "subtypes_presentation":{"incumbent":{"name_i18n":{"en":"Incumbents"},"sort_order":0}}},
            "south":{"name_i18n":{"en":"South ward"},"sort_order":1-north}
        });
    }
    if matches!(id, "P15a" | "P15b" | "P22a" | "P22b") {
        let candidates = doc["candidates"]
            .as_array_mut()
            .context("Missing subtype candidates")?;
        ensure!(candidates.len() == 3);
        candidates[0]["type"] = "north".into();
        candidates[0]["presentation"]["subtype"] = "incumbent".into();
        candidates[1]["type"] = "north".into();
        candidates[1]["presentation"]["subtype"] = "newcomer".into();
        candidates[2]["type"] = "south".into();
        let types = match id {
            "P15a" | "P15b" => {
                let incumbent = u8::from(id == "P15b");
                json!({"north":{"name_i18n":{"en":"North ward"},"sort_order":0,
                    "subtypes_presentation":{
                        "incumbent":{"name_i18n":{"en":"Incumbents"},"sort_order":incumbent},
                        "newcomer":{"name_i18n":{"en":"Newcomers"},"sort_order":1-incumbent}}}})
            }
            "P22a" => json!({"north":{"name":"North ward","sort_order":0,"subtypes_presentation":{
                "incumbent":{"name":"Incumbents","sort_order":0}}},
                "south":{"name":"South ward","sort_order":1}}),
            _ => {
                json!({"north":{"sort_order":0,"subtypes_presentation":{"incumbent":{"sort_order":0}}},
                "south":{"sort_order":1}})
            }
        };
        doc["contests"][0]["presentation"]["types_presentation"] = types;
    }
    if id.starts_with("P16") || id.starts_with("P21") {
        doc["elections"][0]["presentation"]["voting_screen_back_policy"] = "start-screen".into();
        let candidates = doc["candidates"]
            .as_array_mut()
            .context("Missing shuffle candidates")?;
        ensure!(candidates.len() == 3);
        if id.starts_with("P16") {
            for (candidate, kind) in candidates.iter_mut().zip(["north", "south", "east"]) {
                candidate["type"] = kind.into();
            }
            doc["contests"][0]["presentation"]["types_presentation"] = json!({
                "south":{"name_i18n":{"en":"South ward"},"sort_order":0},
                "east":{"name_i18n":{"en":"East ward"},"sort_order":1},
                "north":{"name_i18n":{"en":"North ward"},"sort_order":2}
            });
        } else {
            for candidate in candidates {
                candidate["type"] = "north".into();
            }
        }
    }
    if matches!(id, "P17a" | "P17b") {
        let election = &mut doc["elections"][0];
        election["description"] = "The council meets monthly.".into();
        election["presentation"]["i18n"]["en"]["description"] = "".into();
        election["presentation"]["i18n"]["fr"]["description"] =
            "Choisissez le conseil municipal.".into();
        election["presentation"]["language_conf"]["default_language_code"] =
            if id == "P17a" { "fr" } else { "en" }.into();
        election["presentation"]["start_screen_title_policy"] = "election".into();
    }
    if matches!(
        id,
        "P1a" | "P1b" | "P11a" | "P11b" | "K1a" | "K1b" | "P20a" | "P20b" | "P20c"
    ) {
        let mut board = doc["contests"][0].clone();
        let id_for_board = uuid::Uuid::new_v4().to_string();
        board["id"] = id_for_board.clone().into();
        let external = doc["contests"][0]["external_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("contest");
        board["external_id"] = format!("{external}-2").into();
        doc["contests"][0]["external_id"] = external.to_owned().into();
        fixture::rename(&mut board, "Board seats")?;
        if matches!(id, "P11a" | "P11b" | "K1a" | "K1b") {
            let council_rank = u8::from(id == "P11b");
            let mut school = doc["elections"][0].clone();
            let school_id = uuid::Uuid::new_v4().to_string();
            school["id"] = school_id.clone().into();
            school["external_id"] = format!("{}-2", text(&school["external_id"])?).into();
            fixture::rename(&mut school, "School board")?;
            school["presentation"]["sort_order"] = (1 - council_rank).into();
            doc["elections"][0]["presentation"]["sort_order"] = council_rank.into();
            doc["election_event"]["presentation"]["elections_order"] = "custom".into();
            board["election_id"] = school_id.into();
            doc["elections"]
                .as_array_mut()
                .context("Missing elections")?
                .push(school);
        }
        doc["contests"][0]["presentation"]["sort_order"] = 0.into();
        board["presentation"]["sort_order"] = 1.into();
        if id == "P1a" || id == "P1b" {
            doc["contests"][0]["presentation"]["pagination_policy"] =
                if id == "P1a" { "ballot" } else { "page-one" }.into();
            board["presentation"]["pagination_policy"] =
                if id == "P1a" { "ballot" } else { "page-two" }.into();
        }
        doc["contests"]
            .as_array_mut()
            .context("Missing contests")?
            .push(board);
        let mut link = doc["area_contests"][0].clone();
        link["id"] = uuid::Uuid::new_v4().to_string().into();
        link["contest_id"] = id_for_board.clone().into();
        doc["area_contests"]
            .as_array_mut()
            .context("Missing area links")?
            .push(link);
        for name in ["Dan", "Eve"] {
            let mut candidate = doc["candidates"][0].clone();
            candidate["id"] = uuid::Uuid::new_v4().to_string().into();
            candidate["contest_id"] = id_for_board.clone().into();
            fixture::rename(&mut candidate, name)?;
            doc["candidates"]
                .as_array_mut()
                .context("Missing candidates")?
                .push(candidate);
        }
    }
    if is_kiosk(id) {
        doc["election_event"]["voting_channels"]["kiosk"] = true.into();
        for (i, name) in ["Kiosk offered", "Kiosk withheld"].iter().enumerate() {
            let election = &mut doc["elections"][i];
            fixture::rename(election, name)?;
            election["voting_channels"]["kiosk"] = (i == 0).into();
            election["presentation"]["cast_vote_confirm"] = false.into();
            election["presentation"]["cast_vote_gold_level"] = "no-gold-level".into();
        }
    }
    if matches!(id, "P2a" | "P2b") {
        let mut invalid = doc["candidates"][0].clone();
        invalid["id"] = uuid::Uuid::new_v4().to_string().into();
        fixture::rename(&mut invalid, "Invalid vote")?;
        invalid["presentation"]["is_explicit_invalid"] = true.into();
        invalid["presentation"]["invalid_vote_position"] =
            if id == "P2a" { "top" } else { "bottom" }.into();
        doc["candidates"]
            .as_array_mut()
            .context("Missing candidates")?
            .push(invalid);
    }
    if matches!(id, "S1a" | "S1b" | "S2") {
        let contest_id = text(&doc["contests"][0]["id"])?;
        let alice = text(&doc["candidates"][0]["id"])?;
        let bob = text(&doc["candidates"][1]["id"])?;
        let (blue, green) = if id == "S2" {
            (
                json!({"en":"Blue team","fr":"Équipe bleue"}),
                json!({"fr":"Équipe verte"}),
            )
        } else {
            (json!({"en":"Blue team"}), json!({"en":"Green team"}))
        };
        let slates = json!({
            "version":1, "mobile_candidate_lists":if id == "S1a" { "collapsed" } else { "expanded" },
            "slates":[
                {"id":"blue","name":blue,"members":{contest_id:[alice]}},
                {"id":"green","name":green,"members":{contest_id:[bob]}}
            ]
        });
        doc["elections"][0]["annotations"]["sequent.slates"] =
            serde_json::to_string(&slates)?.into();
        doc["elections"][0]["presentation"]["language_conf"]["default_language_code"] =
            if id == "S2" { "fr" } else { "en" }.into();
    }
    if matches!(id, "P18a" | "P18b") {
        let contest = &mut doc["contests"][0];
        contest["max_votes"] = 2.into();
        if id == "P18b" {
            contest["presentation"]
                .as_object_mut()
                .context("Expected contest presentation")?
                .remove("max_selections_per_type");
        }
        for (idx, kind) in ["north", "north", "south"].iter().enumerate() {
            let candidate = &mut doc["candidates"][idx];
            candidate["type"] = json!(kind);
            candidate["presentation"]
                .as_object_mut()
                .context("Expected candidate presentation")?
                .remove("subtype");
        }
    }
    let named_election = match id {
        "P18a" => Some("One per type"),
        "P18b" => Some("No per-type limit"),
        "P20a" => Some("Custom contest order"),
        "P20b" => Some("Alphabetical contest order"),
        "P20c" => Some("Random contest order"),
        "S1a" => Some("Slate lists collapsed"),
        "S1b" => Some("Slate lists expanded"),
        "S2" => Some("Slate names"),
        "P12a" => Some("Plain contest description"),
        "P12b" => Some("No contest description"),
        "P13a" => Some("Round icons"),
        "P13b" => Some("Square icons"),
        "P14a" => Some("Two columns"),
        "P14b" => Some("One column"),
        "P15a" => Some("Subtypes in order"),
        "P15b" => Some("Subtypes swapped"),
        "P16a" => Some("Lists unshuffled"),
        "P16b" => Some("Lists shuffled"),
        "P17a" => Some("Default French"),
        "P17b" => Some("Default English"),
        "P19a" => Some("Radio marks"),
        "P19b" => Some("Cumulative marks"),
        "P21a" => Some("North list shuffled"),
        "P21b" => Some("North list in place"),
        "P22a" => Some("Lists with configured names"),
        "P22b" => Some("Lists without names"),
        _ => None,
    };
    if let Some(title) = named_election {
        doc["elections"][0]["presentation"]["i18n"]["en"]["name"] = title.into();
    }
    if matches!(id, "P12a" | "P12b") {
        doc["contests"][0]["description"] = if id == "P12a" {
            "Choose one councillor."
        } else {
            ""
        }
        .into();
        doc["contests"][0]["presentation"]["i18n"]["en"]
            .as_object_mut()
            .context("Missing English contest presentation")?
            .remove("description");
    }
    Ok(())
}

fn document(tag: &str, case: Case, pack: Pack) -> Result<Value> {
    let mut doc = fixture::document(tag)?;
    let fields: serde_json::Map<String, Value> = serde_json::from_str(case.fields)?;
    let presentation = match pack {
        Pack::Behaviour => &mut doc["contests"][0]["presentation"],
        Pack::Branding => &mut doc["election_event"]["presentation"],
        Pack::Layout if is_contest_control(case.id) => &mut doc["contests"][0]["presentation"],
        Pack::Layout => &mut doc["elections"][0]["presentation"],
    };
    presentation
        .as_object_mut()
        .context("Missing presentation")?
        .extend(fields);
    doc["keycloak_event_realm"]["attributes"]["credential-input-policy"] = "standard".into();
    // Match the original fixture's voting rules. The P8 reference overrides its
    // minimum and audit location, whereas P3-P14 leave these values unchanged.
    let contest = &mut doc["contests"][0];
    contest["max_votes"] = 1.into();
    contest["winning_candidates_num"] = 1.into();
    match pack {
        Pack::Behaviour => {
            contest["min_votes"] = 0.into();
            let rank = case.id.starts_with("BB5");
            if rank {
                contest["counting_algorithm"] = "instant-runoff".into();
                contest["max_votes"] = 3.into();
            }
            let presentation = &mut contest["presentation"];
            presentation["under_vote_policy"] = "allowed".into();
            presentation["over_vote_policy"] = "allowed-with-msg".into();
            if !case.id.starts_with("BB1") {
                presentation["blank_vote_policy"] = "allowed".into();
            }
            if !case.id.starts_with("BB2") {
                presentation["invalid_vote_policy"] = "allowed".into();
            }
            if case.id.starts_with("BB2") {
                let mut invalid = doc["candidates"][0].clone();
                invalid["id"] = uuid::Uuid::new_v4().to_string().into();
                fixture::rename(&mut invalid, "Invalid vote")?;
                invalid["presentation"]["is_explicit_invalid"] = true.into();
                invalid["presentation"]["invalid_vote_position"] = "top".into();
                doc["candidates"]
                    .as_array_mut()
                    .context("Missing candidates")?
                    .push(invalid);
            }
            doc["elections"][0]["presentation"]["audit_button_cfg"] = "show".into();
        }
        Pack::Branding => {
            contest["min_votes"] = 0.into();
            contest["presentation"]["under_vote_policy"] = "allowed".into();
            doc["elections"][0]["presentation"]["audit_button_cfg"] = "show".into();
        }
        Pack::Layout => {
            contest["min_votes"] = 1.into();
            configure_layout(&mut doc, case.id)?;
        }
    }
    Ok(doc)
}

fn browser(driver: &Driver, case: Case) -> Result<()> {
    let mut child = Command::new("/usr/local/bin/node")
        .arg("/opt/step-e2e/browser/branding-browser.mjs")
        .arg(driver.scratch.path())
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()?;
    let write = child
        .stdin
        .take()
        .context("Missing private browser pipe")
        .and_then(|stdin| {
            Ok(serde_json::to_writer(
                stdin,
                &json!({
                    "case":case.id, "tenant":driver.tenant, "event":driver.event,
                    "user":fixture::voter(&driver.tag,1)
                }),
            )?)
        });
    if write.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    write?;
    ensure!(status.success());
    Ok(())
}

fn manifest(out: &Path, case: Case, pack: Pack, completed: usize, state: &str) -> Result<()> {
    let mut titles = STEPS;
    if is_kiosk(case.id) {
        titles[1] = "Check the open and closed kiosk elections in the Voting Portal";
        titles[2] = if case.id == "K1a" {
            "Match the receipt to the only ballot and verify its kiosk channel"
        } else {
            "Verify the closed election has no stored ballots"
        };
    } else {
        titles[1] = pack.observation();
    }
    let steps = titles.iter().enumerate().map(|(i, title)| json!({
        "title":*title,"status":if i < completed {"passed"} else if i == completed {state} else {"pending"}
    })).collect::<Vec<_>>();
    let row = json!({"schemaVersion":1,"caseId":case.id,"title":case.title,"status":state,
        "buildSha":env::var("STEP_E2E_BUILD_SHA").unwrap_or_default(),"steps":steps,"artifacts":[]});
    let mut file = tempfile::NamedTempFile::new_in(out)?;
    file.write_all(&serde_json::to_vec(&row)?)?;
    file.persist(out.join("run.json"))?;
    Ok(())
}

fn expected_candidate(case: &str) -> &'static str {
    if matches!(case, "P19a" | "P19b" | "S2") {
        "Bob"
    } else {
        "Alice"
    }
}

fn verify_two_openings(verdict: &Value, expected: [(&str, &str); 2]) -> Result<()> {
    let contests = array(&verdict["contests"])?;
    ensure!(contests.len() == 2 && expected[0].0 != expected[1].0);
    for (id, candidate) in expected {
        let mut single = verdict.clone();
        single["contests"] = json!(contests
            .iter()
            .filter(|contest| contest["contest_id"] == id)
            .collect::<Vec<_>>());
        pc08::verify_opening(&single, id, candidate, false)?;
    }
    Ok(())
}

fn is_kiosk(id: &str) -> bool {
    matches!(id, "K1a" | "K1b")
}

fn check_kiosk_rows(rows: &Value, election: &str, receipt: Option<&str>) -> Result<()> {
    if let Some(receipt) = receipt {
        let row = one(rows)?;
        ensure!(receipt.len() >= 16 && receipt.bytes().all(|c| c.is_ascii_hexdigit()));
        ensure!(
            row["ballot_id"] == receipt
                && row["election_id"] == election
                && row["annotations"]["voting_channel"] == "KIOSK"
        );
    } else {
        ensure!(array(rows)?.is_empty());
    }
    Ok(())
}

fn run_case(out: &Path, case: Case, pack: Pack) -> Result<()> {
    let out = out.join(case.id);
    fs::create_dir(&out)?;
    let mut step = 0;
    let result = (|| -> Result<()> {
        let mut advance = |completed| {
            step = completed;
            manifest(&out, case, pack, completed, "running")
        };
        advance(0)?;
        let mut driver = Driver::new(1)?;
        let document = document(&driver.tag, case, pack)?;
        let two_elections = matches!(case.id, "P11a" | "P11b" | "K1a" | "K1b");
        if two_elections {
            driver.import_configuration(&serde_json::to_vec(&document)?)?;
            let authorized = array(&document["elections"])?
                .iter()
                .map(|election| text(&election["external_id"]))
                .collect::<Result<Vec<_>>>()?
                .join("|");
            driver.import_census_for(&authorized)?;
        } else {
            driver.import(&document)?;
        }
        driver.ceremony()?;
        driver.step(&["publish", "--election-event-id", &driver.event])?;
        driver.voting_with_election_count("OPEN", if two_elections { 2 } else { 1 })?;
        if is_kiosk(case.id) {
            driver.step(&[
                "update-event-voting-status",
                "--election-event-id",
                &driver.event,
                "--voting-status",
                "OPEN",
                "--voting-channel",
                "KIOSK",
            ])?;
            let query=driver.query(None,"query ($event:uuid!) {rows:sequent_backend_election(where:{election_event_id:{_eq:$event}}){status}}",json!({"event":driver.event}))?;
            let elections = array(&query["rows"])?;
            ensure!(
                elections.len() == 2
                    && elections
                        .iter()
                        .all(|row| row["status"]["kiosk_voting_status"] == "OPEN")
            );
            advance(1)?;
            browser(&driver, case)?;
            advance(2)?;
            let receipt: Value = serde_json::from_slice(&pc08::read(
                &driver.scratch.path().join("brand-result.json"),
                1024,
            )?)?;
            let expected = if case.id == "K1a" {
                Some(text(&receipt["received"])?)
            } else {
                ensure!(receipt == json!({"withheld":true}));
                None
            };
            let stored=driver.query(None,"query ($event:uuid!){rows:sequent_backend_cast_vote(where:{election_event_id:{_eq:$event}}){ballot_id election_id annotations}}",json!({"event":driver.event}))?;
            check_kiosk_rows(&stored["rows"], &driver.election, expected)?;
            driver.scratch.close()?;
            return manifest(&out, case, pack, 3, "passed");
        }
        let style = revote::published_style(&driver)?;
        advance(1)?;
        browser(&driver, case)?;
        let path = driver.scratch.path();
        let response: Value =
            serde_json::from_slice(&pc08::read(&path.join("brand-result.json"), 1024)?)?;
        let ballot: Value = serde_json::from_slice(&pc08::read(
            &path.join("branding-challenge.json"),
            8 * 1024 * 1024,
        )?)?;
        advance(2)?;
        ensure!(ballot["config"]["public_key"] == style["public_key"]);
        let verdict = pc08::audit(
            &driver,
            "verify",
            json!({
                "auditable_ballot":ballot,"ballot_style":style,"expected_ballot_id":text(&response["challenged"])?
            }),
        )?;
        if matches!(pack, Pack::Behaviour) {
            let id = |name: &str| {
                driver
                    .names
                    .iter()
                    .find(|(_, n)| n.as_str() == name)
                    .map(|(id, _)| id.as_str())
                    .context("Missing candidate")
            };
            verify_behaviour(case.id, &verdict, &driver.contest, id("Alice")?, id("Bob")?)?;
            ensure!(array(&pc08::rows(&driver)?)?.is_empty());
            driver.scratch.close()?;
            return manifest(&out, case, pack, 3, "passed");
        }
        let wanted = expected_candidate(case.id);
        let candidate = driver
            .names
            .iter()
            .find(|(_, name)| name.as_str() == wanted)
            .context("Missing expected synthetic candidate")?
            .0;
        if matches!(case.id, "P1a" | "P1b" | "P20a" | "P20b" | "P20c") {
            let contests = array(&style["contests"])?;
            ensure!(contests.len() == 2);
            let board = contests
                .iter()
                .find(|contest| contest["id"] != driver.contest)
                .context("Missing published Board contest")?;
            let dan = driver
                .names
                .iter()
                .find(|(_, name)| name.as_str() == "Dan")
                .context("Missing expected synthetic Board candidate")?
                .0;
            verify_two_openings(
                &verdict,
                [(&driver.contest, candidate), (text(&board["id"])?, dan)],
            )?;
        } else if matches!(case.id, "P18a" | "P18b") {
            let bob = driver
                .names
                .iter()
                .find(|(_, name)| name.as_str() == "Bob")
                .context("Missing Bob")?
                .0;
            let mut ids = [candidate, bob];
            ids.sort();
            let errors = if case.id == "P18a" {
                json!(["errors.implicit.maxSelectionsPerType"])
            } else {
                json!([])
            };
            pc08::verify_marks(
                &verdict,
                &driver.contest,
                json!(ids),
                json!({candidate:0,bob:0}),
                errors,
                false,
            )?;
        } else {
            pc08::verify_opening(&verdict, &driver.contest, candidate, false)?;
        }
        ensure!(array(&pc08::rows(&driver)?)?.is_empty());
        driver.scratch.close()?;
        manifest(&out, case, pack, 3, "passed")
    })();
    if result.is_err() {
        let _ = manifest(&out, case, pack, step, "failed");
        bail!(
            "Native voting portal case {} failed at step {}",
            case.id,
            step + 1
        );
    }
    Ok(())
}

fn verify_behaviour(
    id: &str,
    verdict: &Value,
    contest_id: &str,
    alice: &str,
    bob: &str,
) -> Result<()> {
    for key in [
        "ciphertext_verified",
        "ballot_id_matches_file",
        "ballot_id_matches_expected",
        "ballot_style_matches",
    ] {
        ensure!(verdict[key] == true);
    }
    ensure!(verdict.get("decode_error") == Some(&Value::Null));
    let row = one(&verdict["contests"])?;
    ensure!(row["contest_id"] == contest_id);
    let mut pair = [alice, bob];
    pair.sort();
    let selected = match id {
        "BB1a" | "BB1b" | "BB1c" | "BB2c" | "BB2d" => json!([]),
        "BB1d" | "BB2a" | "BB2b" | "BB2e" => json!([alice]),
        "BB2f" | "BB2g" | "BB5a" | "BB5b" | "BB5c" | "BB5d" => json!(pair),
        _ => bail!("Unknown ballot policy"),
    };
    ensure!(row["selected_candidate_ids"] == selected);
    ensure!(
        row["is_blank_ballot"] == false
            && row["is_decline_to_vote"] == false
            && row["is_explicit_invalid"] == matches!(id, "BB2a" | "BB2c" | "BB2d")
    );
    if id.starts_with("BB5") {
        let rank = match id {
            "BB5a" => 0,
            "BB5c" => 2,
            _ => 1,
        };
        ensure!(row["ranks"] == json!({alice:0,bob:rank}));
    }
    let errors = match id {
        "BB2f" | "BB2g" => json!(["errors.implicit.selectedMax"]),
        "BB5a" => json!(["errors.implicit.duplicatedPosition"]),
        "BB5c" => json!(["errors.implicit.preferenceOrderWithGaps"]),
        _ => json!([]),
    };
    if id != "BB2a" {
        ensure!(row["invalid_errors"] == errors);
    }
    match id {
        "BB1b" | "BB1c" => ensure!(row["invalid_alerts"] == json!(["errors.implicit.blankVote"])),
        "BB2d" => ensure!(row["invalid_alerts"] == json!(["errors.explicit.alert"])),
        "BB1a" | "BB2c" => ensure!(row["invalid_alerts"] == json!([])),
        _ => {}
    }
    Ok(())
}

pub(super) fn run(out: &Path, selected: Option<&str>, pack: Pack) -> Result<()> {
    ensure!(
        env::var(pack.guard()).as_deref() == Ok("true")
            && env::var("PORTAL_BROWSER_WS_ENDPOINT").as_deref() == Ok("ws://voting-portal:3333/")
            && env::var_os("CI").is_none()
            && env::var_os("GITHUB_ACTIONS").is_none()
    );
    ensure!(selected.is_none() || pack.cases().iter().any(|case| Some(case.id) == selected));
    fs::create_dir_all(out)?;
    let mut all_passed = true;
    for case in pack
        .cases()
        .iter()
        .copied()
        .filter(|case| selected.is_none() || Some(case.id) == selected)
    {
        if let Err(error) = run_case(out, case, pack) {
            eprintln!("{error}");
            all_passed = false;
        }
    }
    ensure!(all_passed, "Native voting portal pack did not pass");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn policy_cases_have_exact_source_titles_and_verify_the_opening() {
        let suite =
            include_str!("../../../../scripts/e2e/robot/battery/portal/ballot-behaviour.robot");
        for case in BEHAVIOUR {
            assert_eq!(suite.lines().filter(|l| *l == case.title).count(), 1);
            let doc = document("0123456789ab", case, Pack::Behaviour).unwrap();
            assert_eq!(
                array(&doc["candidates"]).unwrap().len(),
                if case.id.starts_with("BB2") { 4 } else { 3 }
            );
            assert!(verify_behaviour(case.id, &json!({}), "c", "a", "b").is_err());
        }
        let mut ballot = json!({"ciphertext_verified":true,"ballot_id_matches_file":true,"ballot_id_matches_expected":true,"ballot_style_matches":true,"decode_error":null,"contests":[{"contest_id":"c","selected_candidate_ids":["a","b"],"is_blank_ballot":false,"is_explicit_invalid":false,"is_decline_to_vote":false,"ranks":{"a":0,"b":2},"invalid_errors":["errors.implicit.preferenceOrderWithGaps"]}]});
        verify_behaviour("BB5c", &ballot, "c", "a", "b").unwrap();
        ballot["contests"][0]["ranks"]["b"] = 1.into();
        assert!(verify_behaviour("BB5c", &ballot, "c", "a", "b").is_err());
    }

    #[test]
    fn kiosk_checks_match_only_the_offered_election_and_receipt() {
        let receipt = "123456789abcdef0";
        let rows = json!([{"ballot_id":receipt,"election_id":"offered","annotations":{"voting_channel":"KIOSK"}}]);
        assert!(check_kiosk_rows(&rows, "offered", Some(receipt)).is_ok());
        assert!(check_kiosk_rows(&rows, "withheld", Some(receipt)).is_err());
        assert!(check_kiosk_rows(&rows, "offered", Some("fedcba9876543210")).is_err());
        assert!(check_kiosk_rows(&rows, "offered", None).is_err());
        assert!(check_kiosk_rows(&json!([]), "offered", None).is_ok());
        let mut online = rows.clone();
        online[0]["annotations"]["voting_channel"] = "ONLINE".into();
        assert!(check_kiosk_rows(&online, "offered", Some(receipt)).is_err());
    }

    #[test]
    fn layout_controls_map_only_the_exact_fifty_original_cases() {
        let source =
            include_str!("../../../../scripts/e2e/robot/battery/portal/ballot-layout.robot");
        for case in LAYOUT_CASES {
            assert!(source.lines().any(|line| line == case.title));
            let document = document("000000000000", case, Pack::Layout).unwrap();
            if is_kiosk(case.id) {
                assert_eq!(document["election_event"]["voting_channels"]["kiosk"], true);
                assert_eq!(document["elections"][0]["voting_channels"]["kiosk"], true);
                assert_eq!(document["elections"][1]["voting_channels"]["kiosk"], false);
            }
            if case.id.starts_with("P18") {
                assert_eq!(document["contests"][0]["max_votes"], 2);
                assert_eq!(
                    document["contests"][0]["presentation"]
                        .get("max_selections_per_type")
                        .is_some(),
                    case.id == "P18a"
                );
                assert_eq!(
                    document["candidates"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|c| c["type"].as_str().unwrap())
                        .collect::<Vec<_>>(),
                    ["north", "north", "south"]
                );
            }
            let fields: serde_json::Map<String, Value> = serde_json::from_str(case.fields).unwrap();
            for (key, expected) in fields {
                let scoped = if is_contest_control(case.id) {
                    &document["contests"][0]["presentation"]
                } else {
                    &document["elections"][0]["presentation"]
                };
                assert_eq!(scoped[key], expected);
            }
            if case.id == "P3b" {
                assert_eq!(
                    document["election_event"]["presentation"]["i18n"]["en"]["name"],
                    "Spring council vote"
                );
            }
        }
    }

    #[test]
    fn layout_fixture_preserves_fallback_language_lists_and_one_mark() {
        let build = |id| {
            document(
                "000000000000",
                *LAYOUT_CASES.iter().find(|case| case.id == id).unwrap(),
                Pack::Layout,
            )
            .unwrap()
        };
        let french = build("P9b");
        assert_eq!(
            french["contests"][0]["presentation"]["i18n"]["fr"]["description"],
            "Choisissez un conseiller."
        );
        assert_eq!(french["contests"][0]["min_votes"], 1);
        assert_eq!(french["contests"][0]["max_votes"], 1);
        assert_eq!(
            build("P9c")["elections"][0]["presentation"]["i18n"]["en"]["description"],
            ""
        );
        assert!(build("P12a")["contests"][0]["presentation"]["i18n"]["en"]
            .get("description")
            .is_none());
        assert!(array(&build("P6c")["candidates"])
            .unwrap()
            .iter()
            .all(|c| c["type"] == "council-list"));
        let reversed = build("P10b");
        assert_eq!(
            reversed["contests"][0]["presentation"]["types_presentation"]["north"]["sort_order"],
            1
        );
        assert_eq!(
            reversed["candidates"][0]["presentation"]["subtype"],
            "incumbent"
        );
    }

    #[test]
    fn named_fixtures_distinguish_sorting_language_and_marks() {
        let build = |id| {
            document(
                "000000000000",
                *LAYOUT_CASES.iter().find(|case| case.id == id).unwrap(),
                Pack::Layout,
            )
            .unwrap()
        };
        assert_eq!(
            build("P15b")["contests"][0]["presentation"]["types_presentation"]["north"]
                ["subtypes_presentation"]["newcomer"]["sort_order"],
            0
        );
        assert_eq!(build("P16b")["candidates"][2]["type"], "east");
        assert_eq!(
            build("P17a")["elections"][0]["presentation"]["language_conf"]["default_language_code"],
            "fr"
        );
        assert_eq!(
            build("P19b")["contests"][0]["presentation"]["over_vote_policy"],
            "allowed-with-msg"
        );
        assert_eq!(expected_candidate("P19b"), "Bob");
        assert_eq!(expected_candidate("P16b"), "Alice");
        assert_eq!(
            build("P21a")["contests"][0]["presentation"]["shuffle_category_list"],
            json!(["north"])
        );
        assert_eq!(
            build("P22a")["contests"][0]["presentation"]["types_presentation"]["north"]["name"],
            "North ward"
        );
        assert!(
            build("P22b")["contests"][0]["presentation"]["types_presentation"]["north"]["name"]
                .is_null()
        );
    }

    #[test]
    fn multi_page_and_slate_fixtures_use_explicit_scoped_identities() {
        let build = |id| {
            document(
                "000000000000",
                *LAYOUT_CASES.iter().find(|case| case.id == id).unwrap(),
                Pack::Layout,
            )
            .unwrap()
        };
        let two = build("P1b");
        let list = build("P11b");
        assert_eq!(
            list["election_event"]["presentation"]["elections_order"],
            "custom"
        );
        assert_eq!(list["elections"][0]["presentation"]["sort_order"], 1);
        assert_eq!(list["elections"][1]["presentation"]["sort_order"], 0);
        assert_eq!(
            list["contests"][1]["election_id"],
            list["elections"][1]["id"]
        );
        let board = &two["contests"][1];
        assert_eq!(board["presentation"]["pagination_policy"], "page-two");
        assert_eq!(
            two["contests"][0]["presentation"]["pagination_policy"],
            "page-one"
        );
        assert_eq!(two["area_contests"][1]["contest_id"], board["id"]);
        assert_eq!(two["area_contests"][1]["area_id"], two["areas"][0]["id"]);
        assert_eq!(two["candidates"][3]["contest_id"], board["id"]);
        assert_ne!(board["external_id"], two["contests"][0]["external_id"]);
        assert_eq!(
            build("P2b")["candidates"][3]["presentation"]["invalid_vote_position"],
            "bottom"
        );
        let slate = build("S2");
        let slates: Value = serde_json::from_str(
            slate["elections"][0]["annotations"]["sequent.slates"]
                .as_str()
                .unwrap(),
        )
        .unwrap();
        let contest = slate["contests"][0]["id"].as_str().unwrap();
        assert_eq!(slates["slates"][1]["name"], json!({"fr":"Équipe verte"}));
        assert_eq!(
            slates["slates"][1]["members"][contest],
            json!([slate["candidates"][1]["id"]])
        );
        assert_eq!(expected_candidate("S2"), "Bob");
    }

    #[test]
    fn per_type_openings_require_the_exact_pair_and_error() {
        let error = json!(["errors.implicit.maxSelectionsPerType"]);
        let mut verdict = json!({"ciphertext_verified":true, "ballot_id_matches_file":true,
            "ballot_id_matches_expected":true, "ballot_style_matches":true, "decode_error":null,
            "contests":[{"contest_id":"council","selected_candidate_ids":["a","b"],"ranks":{"a":0,"b":0},
                "invalid_errors":error,"invalid_alerts":[],"is_blank_ballot":false,
                "is_explicit_invalid":false,"is_decline_to_vote":false}]});
        let verify = |v: &Value, errors| {
            pc08::verify_marks(
                v,
                "council",
                json!(["a", "b"]),
                json!({"a":0,"b":0}),
                errors,
                false,
            )
        };
        assert!(verify(&verdict, error.clone()).is_ok());
        assert!(verify(&verdict, json!([])).is_err());
        verdict["contests"][0]["invalid_errors"] = json!([]);
        assert!(verify(&verdict, json!([])).is_ok());
        assert!(verify(&verdict, error).is_err());
        verdict["contests"][0]["selected_candidate_ids"] = json!(["a", "c"]);
        assert!(verify(&verdict, json!([])).is_err());
    }

    #[test]
    fn two_contest_verification_rejects_misassigned_or_missing_selections() {
        let result = |id: &str, candidate: &str| {
            json!({
                "contest_id":id,"selected_candidate_ids":[candidate],"ranks":{candidate:0},
                "invalid_errors":[],"invalid_alerts":[],"is_blank_ballot":false,
                "is_explicit_invalid":false,"is_decline_to_vote":false
            })
        };
        let verdict = json!({"ciphertext_verified":true, "ballot_id_matches_file":true,
            "ballot_id_matches_expected":true,"ballot_style_matches":true,"decode_error":null,
            "contests":[result("board","dan"),result("council","alice")]});
        assert!(verify_two_openings(&verdict, [("council", "alice"), ("board", "dan")]).is_ok());
        assert!(verify_two_openings(&verdict, [("council", "dan"), ("board", "alice")]).is_err());
        assert!(
            verify_two_openings(&verdict, [("council", "alice"), ("council", "alice")]).is_err()
        );
    }

    #[test]
    fn all_nine_exact_robot_cases_keep_the_same_vote() {
        let baseline = include_str!(
            "../../../../scripts/e2e/robot/battery/event/event-branding-in-portal.robot"
        )
        .split("*** Test Cases ***")
        .nth(1)
        .unwrap()
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with(char::is_whitespace))
        .collect::<Vec<_>>();
        assert_eq!(baseline, CASES.map(|case| case.title));
        assert_eq!(
            CASES
                .map(|case| case.id)
                .into_iter()
                .collect::<HashSet<_>>()
                .len(),
            9
        );
        for case in CASES {
            let doc = document("000000000000", case, Pack::Branding).unwrap();
            assert_eq!(doc["contests"][0]["max_votes"], 1);
            assert_eq!(doc["contests"][0]["min_votes"], 0);
            assert_eq!(
                doc["elections"][0]["presentation"]["audit_button_cfg"],
                "show"
            );
            assert_eq!(
                doc["keycloak_event_realm"]["attributes"]["credential-input-policy"],
                "standard"
            );
            let fields: serde_json::Map<String, Value> = serde_json::from_str(case.fields).unwrap();
            for (key, value) in fields {
                assert_eq!(doc["election_event"]["presentation"][key], value);
            }
        }
    }
}
