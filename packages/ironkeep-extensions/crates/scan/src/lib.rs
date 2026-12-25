// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Identity documents and faces, read by a scanner service.

mod camera;
mod dates;
mod names;
mod pages;
mod reading;
mod report;
mod routes;
mod rules;
mod services;
mod sessions;
mod settings;
mod step;
mod text;

use ironkeep::{Asset, Extension, ik_core, ik_login};

/// A setting of a realm has a mistake. What it says is for administrators, in the log, and never has the value.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
struct BadSettings(String);

impl BadSettings {
    fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }
}

/// What this crate adds to the server.
pub const EXTENSION: Extension = Extension {
    name: "scan",
    core: ik_core::extend::Extension {
        kinds: include_str!("kinds.tsv"),
        texts: &[("en", include_str!("../texts/en.txt")), ("es", include_str!("../texts/es.txt"))],
        ..ik_core::extend::Extension::NONE
    },
    login: ik_login::extend::Extension { steps: &[&step::Scan], ..ik_login::extend::Extension::NONE },
    routes: Some(routes::router),
    assets: &[Asset {
        path: "web/document-capture.js",
        kind: "text/javascript; charset=utf-8",
        content: include_bytes!("../../../web/dist/document-capture.js"),
    }],
    ..Extension::NONE
};
