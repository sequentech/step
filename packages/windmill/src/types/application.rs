// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use serde::{Deserialize, Serialize};
use strum_macros::{Display, EnumString, EnumVariantNames};

#[derive(
    Display, Debug, PartialEq, Eq, Clone, EnumString, EnumVariantNames, Serialize, Deserialize,
)]
pub enum ApplicationStatus {
    PENDING,
    ACCEPTED,
    REJECTED,
}

#[derive(
    Display, Debug, PartialEq, Eq, Clone, EnumString, EnumVariantNames, Serialize, Deserialize,
)]
pub enum ApplicationType {
    AUTOMATIC,
    MANUAL,
}

#[allow(non_camel_case_types)]
#[derive(
    Display,
    Default,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    EnumVariantNames,
    Serialize,
    Deserialize,
)]
pub enum ApplicationRejectReason {
    #[strum(to_string = "insufficient-information")]
    INSUFFICIENT_INFORMATION,
    #[strum(to_string = "no-matching-voter")]
    NO_VOTER,
    #[strum(to_string = "voter-already-approved")]
    ALREADY_APPROVED,
    #[strum(to_string = "identity-not-verified")]
    IDENTITY_NOT_VERIFIED,
    /// A registry voter matched, but some of the compared details differ,
    /// so an officer reviews the enrollment.
    #[strum(to_string = "details-differ")]
    DETAILS_DIFFER,
    /// The applicant's email belongs to another voter, and Keycloak keeps
    /// emails unique.
    #[strum(to_string = "email-in-use")]
    EMAIL_IN_USE,
    /// The applicant's mobile phone number belongs to another voter, and the
    /// realm's duplicate identity policy rejects repeated phone numbers.
    #[strum(to_string = "phone-in-use")]
    PHONE_IN_USE,
    /// The applicant's passport (ID card) number belongs to another voter,
    /// and the realm's duplicate identity policy rejects repeated ones.
    #[strum(to_string = "passport-in-use")]
    PASSPORT_IN_USE,
    #[default]
    #[strum(to_string = "other")]
    OTHER, //mandatory comment
}

/// What an enrollment whose identity matches no voter of the census becomes.
#[allow(non_camel_case_types)]
#[derive(
    Display,
    Default,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    EnumVariantNames,
    Serialize,
    Deserialize,
)]
pub enum NoMatchingVoterPolicy {
    /// Rejected automatically.
    #[default]
    REJECT,
    /// Formerly: pending, for an election manager to review. No longer
    /// followed: the approval matrix's rejection stands (COMELEC Annex B),
    /// and the request is logged.
    PENDING_APPROVAL,
}

#[allow(non_camel_case_types)]
#[derive(
    Display, Debug, PartialEq, Eq, Clone, EnumString, EnumVariantNames, Serialize, Deserialize,
)]
pub enum ApplicationsError {
    #[strum(serialize = "Approved_Voter")]
    #[strum(to_string = "Approved_Voter")]
    APPROVED_VOTER,
}
