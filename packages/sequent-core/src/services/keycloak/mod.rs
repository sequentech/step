// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

mod admin_client;
mod idp_lookup_table;
mod path_segment;
mod permission;
mod realm;
mod realm_attributes;
mod realm_password_policy;
mod role;
#[cfg(test)]
mod test_support;
mod user;

#[cfg(test)]
mod path_segment_tests;

pub use self::admin_client::*;
pub use self::idp_lookup_table::*;
pub use self::path_segment::*;
pub use self::permission::*;
pub use self::realm::*;
pub use self::realm_attributes::*;
pub use self::realm_password_policy::*;
pub use self::role::*;
pub use self::user::*;

#[cfg(test)]
mod realm_scope_tests;
