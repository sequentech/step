// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `BallotBuilderRefusals`: the reason the product's ballot style builder gives for
//! an event or candidate setting, ported from
//! `scripts/e2e/robot/battery/event/BallotBuilderRefusals.py`.
//!
//! The builder is sequent-core `create_ballot_style`, run through the
//! `battery_rules` example by `ElectionRules`. It reads the event presentation
//! with the same typed structs the import writes through and reports serde's
//! reason; for the event presentation it is quoted in Rust's debug form, so
//! escaped quotes are read as plain ones.

use super::election_rules::ElectionRules;
use super::py::{self, assertion, repr_str};
use crate::exec::Ctx;
use crate::library::{no_state, Args, KeywordDef, KwResult, LibraryDef, Scope};
use crate::value::Value;

fn plain(text: &str) -> String {
    text.replace("\\\"", "\"")
}

fn refused_because(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let reason = args.string("reason")?;
    let refused = ctx.with_library::<ElectionRules, _>("ElectionRules", |rules, ctx| {
        rules
            .published(ctx)
            .map(|published| published.get("refused").cloned())
    })??;
    let Some(refused) = refused.filter(|value| !value.is_null()) else {
        return Err(assertion("The ballot style builder accepted the setting"));
    };
    let text = py::str(&refused);
    if !plain(&text).contains(&reason) {
        return Err(assertion(format!(
            "Refusal {} does not mention {}",
            repr_str(&py::head(&text, 600)),
            repr_str(&reason)
        )));
    }
    ctx.info(format!(
        "The ballot style builder refused it: {}",
        py::head(&plain(&text), 600)
    ));
    Ok(Value::None)
}

/// The library definition.
pub fn library() -> LibraryDef {
    LibraryDef {
        name: "BallotBuilderRefusals".into(),
        scope: Scope::Test,
        create: no_state,
        keywords: vec![KeywordDef::native(
            "the ballot style builder should refuse it because \"${reason}\"",
            &[],
            refused_because,
        )],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// From `BallotBuilderReasonTests.test_a_debug_quoted_reason_reads_as_serde_wrote_it`
    /// in event/test_event_contracts.py.
    #[test]
    fn a_debug_quoted_reason_reads_as_serde_wrote_it() {
        assert_eq!(
            plain(r#"Error("invalid type: string \"robot-x\", expected a boolean")"#),
            r#"Error("invalid type: string "robot-x", expected a boolean")"#
        );
    }

    /// From `BallotBuilderReasonTests.test_a_reason_without_quotes_is_unchanged`.
    #[test]
    fn a_reason_without_quotes_is_unchanged() {
        assert_eq!(
            plain("urls[0]: missing field `url`"),
            "urls[0]: missing field `url`"
        );
    }
}
