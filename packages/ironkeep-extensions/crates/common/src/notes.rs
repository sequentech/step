// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What a login remembers, for code that needs only to read texts from it.

use ironkeep::{ik_login::Turn, ik_model::Map};

/// Texts by name. A login has them, and tests make them up.
pub trait Notes {
    fn text(&self, name: &str) -> Option<String>;

    /// The same without the space around it. None if nothing is left.
    fn filled(&self, name: &str) -> Option<String> {
        let text = self.text(name)?;
        let text = text.trim();
        (!text.is_empty()).then(|| text.to_owned())
    }
}

impl Notes for Turn {
    fn text(&self, name: &str) -> Option<String> {
        self.note(name)
    }
}

impl Notes for Map<String> {
    fn text(&self, name: &str) -> Option<String> {
        self.get(name).cloned()
    }
}
