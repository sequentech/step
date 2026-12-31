// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Claims in the form that Hasura reads: a list is the text of an array of Postgres, `{"a", "b"}`.

mod elections;
mod kept;
mod platform;

pub(crate) use elections::AuthorizedElections;

use crate::settings::is_on;
use ironkeep::{
    ik_core::{
        extend::ClaimMapper,
        mapper::{Claims, Context, Target, put},
    },
    ik_model::Map,
};
use serde_json::Value;

/// `hasura-multivalued-oidc-usermodel-attribute-mapper`: all values of an attribute, or none of them, as such a list.
pub(crate) struct Attribute;

/// The settings that both mappers have.
const ATTRIBUTE: &str = "user.attribute";
const AGGREGATE: &str = "aggregate.attrs";

impl ClaimMapper for Attribute {
    fn id(&self) -> &'static str {
        "hasura-multivalued-oidc-usermodel-attribute-mapper"
    }

    fn needs_groups(&self) -> bool {
        true
    }

    fn apply(&self, settings: &Map<String>, _: Target, context: &Context<'_>, claims: &mut Claims) {
        put(settings, claims, Value::String(array(&values(settings, context))));
    }
}

/// What the user, or else a group of theirs, has under the name that the settings say.
fn values(settings: &Map<String>, context: &Context<'_>) -> Vec<String> {
    let Some(name) = settings.get(ATTRIBUTE) else { return Vec::new() };
    context.attribute(name, is_on(settings.get(AGGREGATE).map(String::as_str)))
}

/// An array of Postgres. What has a meaning there is escaped, or a value could become several.
fn array(values: &[String]) -> String {
    let quoted = values.iter().map(|value| format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\"")));
    format!("{{{}}}", quoted.collect::<Vec<_>>().join(", "))
}

#[cfg(test)]
mod tests {
    use super::array;

    #[test]
    fn lists_are_arrays_of_postgres() {
        for (values, text) in [
            (vec![], "{}"),
            (vec!["a"], r#"{"a"}"#),
            (vec!["a", "b c"], r#"{"a", "b c"}"#),
            (vec![r#"a", "b"#], r#"{"a\", \"b"}"#),
            (vec![r"a\"], r#"{"a\\"}"#),
        ] {
            let values: Vec<_> = values.into_iter().map(str::to_owned).collect();
            assert_eq!(array(&values), text);
        }
    }
}
