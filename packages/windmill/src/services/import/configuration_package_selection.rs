// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What the operator chose to import from a delivery. This is an
//! application-time request between Admin Portal, Harvest and Windmill; it is
//! not part of the signed package design, its manifest or the WASM interface,
//! so it lives here rather than in `sequent_core`'s shared package contract.

use sequent_core::election_config::package_contract::Section;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// The selection name of the event's census: imported with the event's own
/// zip, so it is selected exactly when the election event is.
pub const CENSUS_SELECTION: &str = "census";

/// What the operator chose to import, as opposed to
/// [`sequent_core::election_config::package_contract::Requirements`], which
/// say what the delivery must carry. Absent (older clients) means every
/// section the delivery carries. On the wire it is the list of kebab-case
/// section names plus [`CENSUS_SELECTION`]; an unknown or repeated name, or a
/// census choice that differs from the election event's, is refused: the
/// signed event zip is applied whole and never rewritten.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Vec<String>", into = "Vec<String>")]
pub struct Selection {
    sections: BTreeSet<Section>,
}

impl Selection {
    /// Every section and the census: what a client that does not choose gets.
    pub fn all() -> Self {
        Selection {
            sections: Section::APPLY_ORDER.into_iter().collect(),
        }
    }

    pub fn includes(&self, section: Section) -> bool {
        self.sections.contains(&section)
    }

    /// The census follows the election event.
    pub fn includes_census(&self) -> bool {
        self.includes(Section::ElectionEvent)
    }

    /// Parse the wire list strictly.
    pub fn parse<S: AsRef<str>>(names: &[S]) -> Result<Self, String> {
        let mut sections = BTreeSet::new();
        let mut census = false;
        for name in names {
            let name = name.as_ref();
            if name == CENSUS_SELECTION {
                if std::mem::replace(&mut census, true) {
                    return Err(format!("'{name}' is selected more than once"));
                }
                continue;
            }
            let section: Section =
                serde_json::from_value(serde_json::Value::String(name.to_owned()))
                    .map_err(|_| format!("'{name}' is not an importable section"))?;
            if !sections.insert(section) {
                return Err(format!("'{name}' is selected more than once"));
            }
        }
        if census != sections.contains(&Section::ElectionEvent) {
            return Err("the census is imported with the election event and must be selected exactly when it is".into());
        }
        Ok(Selection { sections })
    }

    /// The wire names in apply order, census right after the event.
    pub fn names(&self) -> Vec<String> {
        let mut names = Vec::new();
        for section in Section::APPLY_ORDER {
            if self.includes(section) {
                names.push(
                    serde_json::to_value(section)
                        .ok()
                        .and_then(|v| v.as_str().map(str::to_owned))
                        .unwrap_or_default(),
                );
                if section == Section::ElectionEvent {
                    names.push(CENSUS_SELECTION.to_owned());
                }
            }
        }
        names
    }
}

impl TryFrom<Vec<String>> for Selection {
    type Error = String;
    fn try_from(names: Vec<String>) -> Result<Self, String> {
        Selection::parse(&names)
    }
}

impl From<Selection> for Vec<String> {
    fn from(selection: Selection) -> Self {
        selection.names()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_selection_is_the_exact_list_of_known_names() {
        let all = Selection::all();
        assert_eq!(all.names().len(), 9, "eight sections and the census");
        assert_eq!(Selection::parse(&all.names()).unwrap(), all);
        let without_trustees: Vec<String> = all
            .names()
            .into_iter()
            .filter(|name| name != "trustees")
            .collect();
        let selection = Selection::parse(&without_trustees).unwrap();
        assert!(!selection.includes(Section::Trustees));
        assert!(selection.includes(Section::MessageTemplates));
        assert!(selection.includes_census());
        // The wire shape round-trips through serde.
        let wire = serde_json::to_value(&selection).unwrap();
        assert_eq!(wire, serde_json::json!(without_trustees));
        assert_eq!(
            serde_json::from_value::<Selection>(wire).unwrap(),
            selection
        );
        // Nothing selected is a valid, explicit choice.
        assert!(!Selection::parse::<&str>(&[])
            .unwrap()
            .includes(Section::TenantSettings));
    }

    #[test]
    fn a_selection_refuses_unknown_repeated_or_split_census_names() {
        for names in [
            &["trustee"][..],
            &["Trustees"],
            &["projects"],
            &[""],
            &["tenant-settings", "tenant-settings"],
            &["election-event", "census", "census"],
            // The census is in the signed event zip: never one without the other.
            &["census"],
            &["election-event"],
        ] {
            assert!(Selection::parse(names).is_err(), "{names:?}");
            let wire = serde_json::json!(names);
            assert!(serde_json::from_value::<Selection>(wire).is_err());
        }
        assert!(serde_json::from_value::<Selection>(serde_json::json!([1])).is_err());
    }
}
