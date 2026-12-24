// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

mod aws_secret_manager;
mod env_var_master_secret;
mod hashicorp_vault;
pub mod vault;

#[cfg(test)]
mod tests;

/// Held by the tests that set the environment variables the secrets backends
/// read.
#[cfg(test)]
pub(crate) static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub use vault::*;
