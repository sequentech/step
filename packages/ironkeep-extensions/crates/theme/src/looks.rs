// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The looks that realms choose with `loginTheme`, by the names that they have in Keycloak.

use crate::texts::{self, File};
use ironkeep::ik_core::extend::Look;

/// The same picture as `logo.svg`, as an address: the pages need no other request for it.
const LOGO: &str = include_str!("../looks/logo.txt");

/// The first pages, made for Keycloak's own templates.
const CLASSIC: &[(&str, &str)] = &[
    ("accent", "#0F054C"),
    ("on-accent", "#FFFFFF"),
    ("font", "Roboto, Helvetica, Arial, sans-serif"),
    ("radius", "4px"),
    ("scheme", "light"),
];

/// The pages of `packages/keycloak-ui`. Their white logo needs a dark background, so here the other one takes its place.
const MODERN: &[(&str, &str)] = &[
    ("accent", "#0d796a"),
    ("on-accent", "#ffffff"),
    ("font", "\"Avenir Next\", \"Segoe UI\", Roboto, system-ui, sans-serif"),
    ("radius", "10px"),
    ("scheme", "light"),
];

pub const ALL: &[Look] = &[
    look("sequent.admin-portal", CLASSIC, &[]),
    look("sequent.voting-portal", CLASSIC, texts::VOTING),
    look("sequent-ui-admin", MODERN, &[]),
    look("sequent-ui-architect", MODERN, &[]),
    look("sequent-ui-voting", MODERN, texts::VOTING),
];

const fn look(name: &'static str, tokens: &'static [(&'static str, &'static str)], texts: &'static [File]) -> Look {
    Look { name, logo: Some(LOGO), tokens, texts }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_address_is_the_picture() {
        let picture = include_str!("../looks/logo.svg");
        let (_, picture) = picture.split_once("-->\n").unwrap();
        let mut address = LOGO.strip_prefix("data:image/svg+xml,").unwrap().to_owned();
        for (code, sign) in [("%20", " "), ("%22", "\""), ("%3E", ">"), ("%3C", "<"), ("%23", "#"), ("%25", "%")] {
            address = address.replace(code, sign);
        }
        assert_eq!(address, picture.trim_end());
    }

    /// The names are those of the folders of the themes, and of `themes.json` in `packages/keycloak-ui`.
    #[test]
    fn looks_have_all_that_pages_take() {
        let names = ["accent", "on-accent", "font", "radius", "scheme"];
        for look in ALL {
            assert_eq!(look.tokens.iter().map(|(name, _)| *name).collect::<Vec<_>>(), names, "{}", look.name);
        }
    }
}
