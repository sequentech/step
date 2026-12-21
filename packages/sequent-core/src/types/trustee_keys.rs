// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Names the services share for trustee keys sealed to the HSM: the step-up
//! sign-in a trustee's member makes to open them, and the records that say a
//! trustee's keys are sealed.

/// The audience a step-up token for trustee keys is issued for.
pub const TRUSTEE_KEYS_AUDIENCE: &str = "sequent-trustee-keys";

/// The Keycloak client scope a step-up for trustee keys requests.
pub const TRUSTEE_KEYS_CLIENT_SCOPE: &str = "trustee-keys";

/// How long after the step-up sign-in its token opens trustee keys.
pub const TRUSTEE_KEYS_MAX_AUTH_AGE_SECONDS: i64 = 300;

/// The client a step-up for trustee keys is made in.
pub const TRUSTEE_KEYS_PORTAL_CLIENT: &str = "admin-portal";

/// The trustee annotation that holds the trustee's
/// [`TrusteeKeysCustody`](crate::types::ceremonies::TrusteeKeysCustody).
pub const TRUSTEE_KEYS_CUSTODY_ANNOTATION: &str = "keys_custody";

/// The prefix of the keys ceremony annotations that mark a trustee's keys
/// as sealed.
pub const TRUSTEE_SEALED_KEYS_MARKER_PREFIX: &str = "trustee:sealed-keys:";
