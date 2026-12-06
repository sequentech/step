// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Who may sign a request. One rule serves the waiting list, the signers
//! a request shows, its count, the request view and the final check. It
//! reads only what the final check verifies before the signing service
//! is asked anything, so listing many requests asks the service nothing.

use super::member_certificates::NO_TRUSTEE_REFUSAL;
use super::member_keys::configured_service;
use super::requests::is_the_trustee;
use super::signers::Signer;
use super::{SigningCaller, SigningResult};
use crate::postgres::signing::{SigningMemberKeyRow, SigningRequestRow};
use anyhow::{Context, Result};
use deadpool_postgres::Transaction;
use sequent_core::signing::{
    DocumentKind, MemberKeyStatus, RequesterSigning, SigningAction, SigningRule,
};
use serde::Serialize;
use strum_macros::Display;

/// Why a disabled server-held key signs nothing.
pub const KEY_DISABLED_REFUSAL: &str = "Your server-held key is disabled.";

/// Whether this server signs with signers' server-held keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ServerHeldAvailability {
    Available,
    NotConfigured,
}

impl ServerHeldAvailability {
    /// This server's, from its signing service configuration.
    pub fn configured() -> Result<Self> {
        Ok(match configured_service()? {
            Some(_) => ServerHeldAvailability::Available,
            None => ServerHeldAvailability::NotConfigured,
        })
    }
}

/// How a request's signers sign it, which decides what each one needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignatureCustody {
    /// With the key the server holds for them. A document signature also
    /// needs the key's staff certificate.
    ServerHeld,
    /// With what they hold themselves: a certificate file or a device.
    SignerHeld,
}

impl SignatureCustody {
    /// The custody of a request in the legacy mode: server-held keys where
    /// this server holds them, except a PDF a certificate file already
    /// signed, since one PDF carries one kind of signature.
    pub fn of_legacy_request(
        action: SigningAction,
        server_held: ServerHeldAvailability,
        certificate_signed: bool,
    ) -> Self {
        let keeps_certificates = action.document() == DocumentKind::Pdf && certificate_signed;
        if server_held == ServerHeldAvailability::Available && !keeps_certificates {
            SignatureCustody::ServerHeld
        } else {
            SignatureCustody::SignerHeld
        }
    }
}

/// A member's server-held key, as far as signing with it goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberKeyState {
    /// No key yet: their first signature creates it.
    Missing,
    /// Active, without its certificate yet.
    Uncertified,
    /// Active, with its certificate.
    Certified,
    /// Disabled: it signs nothing more.
    Disabled,
}

impl MemberKeyState {
    pub fn of(key: Option<&SigningMemberKeyRow>) -> Self {
        match key {
            None => MemberKeyState::Missing,
            Some(key) if key.status != MemberKeyStatus::Active => MemberKeyState::Disabled,
            Some(key) if key.certificate.is_none() => MemberKeyState::Uncertified,
            Some(_) => MemberKeyState::Certified,
        }
    }
}

/// Whether a member may sign a request, or the first reason they may not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Display)]
#[serde(rename_all = "kebab-case")]
#[strum(serialize_all = "kebab-case")]
pub enum SignerEligibility {
    Eligible,
    /// Without the action's sign permission.
    NoPermission,
    /// The request is for a Post they don't sign for.
    OutsidePost,
    /// They started it, and its rule doesn't let its requester sign.
    Requester,
    /// A trustee's request, and they are not that trustee.
    NotTheTrustee,
    /// Their server-held key signs a document only with a certificate,
    /// which only a member linked to a trustee gets.
    NoTrusteeLink,
    /// Their server-held key is disabled.
    KeyDisabled,
}

impl SignerEligibility {
    /// What the final check answers someone who may not sign.
    pub fn refusal_message(self) -> Option<&'static str> {
        match self {
            SignerEligibility::Eligible => None,
            SignerEligibility::NoPermission => {
                Some("You don't have the permission to sign this action.")
            }
            SignerEligibility::OutsidePost => {
                Some("This request is for a Post you don't sign for.")
            }
            SignerEligibility::Requester => {
                Some("The person who started this request can't sign it.")
            }
            SignerEligibility::NotTheTrustee => Some("Only the request's trustee can sign it."),
            SignerEligibility::NoTrusteeLink => Some(NO_TRUSTEE_REFUSAL),
            SignerEligibility::KeyDisabled => Some(KEY_DISABLED_REFUSAL),
        }
    }
}

/// What the rule reads of a request.
#[derive(Debug, Clone, Copy)]
pub struct RequestTerms {
    pub action: SigningAction,
    pub requester_signing: RequesterSigning,
    pub custody: SignatureCustody,
}

impl RequestTerms {
    pub fn of(request: &SigningRequestRow, custody: SignatureCustody) -> Result<Self> {
        let rule: SigningRule = serde_json::from_value(request.rule_snapshot.clone())
            .context("Error reading the request's rule")?;
        Ok(RequestTerms {
            action: request.action,
            requester_signing: rule.requester_signing_effective(),
            custody,
        })
    }
}

/// What the rule reads of a member.
#[derive(Debug, Clone, Copy)]
pub struct MemberStanding {
    /// Holds the action's sign permission.
    pub permitted: bool,
    /// Signs for the request's Post.
    pub in_post: bool,
    /// Started the request.
    pub requester: bool,
    /// Is the request's trustee (only a trustee's request reads it).
    pub the_trustee: bool,
    /// Their account names a trustee.
    pub trustee_linked: bool,
    pub key: MemberKeyState,
}

impl MemberStanding {
    /// The caller's standing, from their token.
    pub fn of_caller(
        caller: &SigningCaller,
        request: &SigningRequestRow,
        the_trustee: bool,
        key: MemberKeyState,
    ) -> Self {
        MemberStanding {
            permitted: caller.has(request.action.sign_permission()),
            in_post: caller.signs_for(request.permission_label.as_deref()),
            requester: caller.user_id == request.requested_by,
            the_trustee,
            trustee_linked: caller.trustee.is_some(),
            key,
        }
    }

    /// A listed signer's standing: the people [`super::signers::list_signers`]
    /// lists hold the action's sign permission; the trustee their account
    /// names is the one their token carries.
    pub fn of_signer(
        signer: &Signer,
        request: &SigningRequestRow,
        trustee_name: Option<&str>,
        key: MemberKeyState,
    ) -> Self {
        let the_trustee = request.trustee_id.is_some()
            && trustee_name.is_some_and(|name| signer.trustee.as_deref() == Some(name));
        MemberStanding {
            permitted: true,
            in_post: signer.eligible_for(request.permission_label.as_deref()),
            requester: signer.user_id == request.requested_by,
            the_trustee,
            trustee_linked: signer.trustee.is_some(),
            key,
        }
    }
}

/// Whether a member may sign a request, the way the final check decides
/// it before it asks the signing service for a certificate.
pub fn signer_eligibility(request: &RequestTerms, member: &MemberStanding) -> SignerEligibility {
    if !member.permitted {
        return SignerEligibility::NoPermission;
    }
    if !member.in_post {
        return SignerEligibility::OutsidePost;
    }
    if member.requester && request.requester_signing == RequesterSigning::NotAllowed {
        return SignerEligibility::Requester;
    }
    if request.action.is_trustee() && !member.the_trustee {
        return SignerEligibility::NotTheTrustee;
    }
    if request.custody == SignatureCustody::ServerHeld {
        if member.key == MemberKeyState::Disabled {
            return SignerEligibility::KeyDisabled;
        }
        let needs_certificate = request.action.document() != DocumentKind::NoDocument
            && matches!(
                member.key,
                MemberKeyState::Missing | MemberKeyState::Uncertified
            );
        if needs_certificate && !member.trustee_linked {
            return SignerEligibility::NoTrusteeLink;
        }
    }
    SignerEligibility::Eligible
}

/// [`signer_eligibility`] of the caller, from their token.
pub async fn caller_eligibility(
    transaction: &Transaction<'_>,
    caller: &SigningCaller,
    request: &SigningRequestRow,
    custody: SignatureCustody,
    key: MemberKeyState,
) -> SigningResult<SignerEligibility> {
    let terms = RequestTerms::of(request, custody)?;
    let the_trustee =
        request.action.is_trustee() && is_the_trustee(transaction, caller, request).await?;
    let standing = MemberStanding::of_caller(caller, request, the_trustee, key);
    Ok(signer_eligibility(&terms, &standing))
}

/// Whether the people who may still sign a waiting request can give it the
/// signatures it needs. The request's number of signatures stays the one
/// its rule fixed when it started: only who counts towards it changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum Completion {
    CanComplete,
    /// It still needs `needed` signatures and only `available` people who
    /// haven't signed may sign it.
    CannotComplete {
        needed: u32,
        available: u32,
    },
}

/// [`Completion`] of a request needing `required` signatures, with `signed`
/// of them made and the eligibility of each person who hasn't signed.
pub fn completion(
    required: i32,
    signed: usize,
    pending: impl IntoIterator<Item = SignerEligibility>,
) -> Completion {
    let required = u32::try_from(required).unwrap_or(0);
    let signed = u32::try_from(signed).unwrap_or(u32::MAX);
    let needed = required.saturating_sub(signed);
    let eligible = pending
        .into_iter()
        .filter(|eligibility| *eligibility == SignerEligibility::Eligible)
        .count();
    let available = u32::try_from(eligible).unwrap_or(u32::MAX);
    if available >= needed {
        Completion::CanComplete
    } else {
        Completion::CannotComplete { needed, available }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use SignerEligibility::*;

    fn report(custody: SignatureCustody) -> RequestTerms {
        RequestTerms {
            action: SigningAction::GenerateReports,
            requester_signing: RequesterSigning::NotAllowed,
            custody,
        }
    }

    fn sbei() -> MemberStanding {
        MemberStanding {
            permitted: true,
            in_post: true,
            requester: false,
            the_trustee: false,
            trustee_linked: true,
            key: MemberKeyState::Missing,
        }
    }

    /// The demo admin: every Post's label, no trustee.
    fn admin() -> MemberStanding {
        MemberStanding {
            trustee_linked: false,
            ..sbei()
        }
    }

    #[test]
    fn a_linked_sbei_signs_a_report() {
        let request = report(SignatureCustody::ServerHeld);
        assert_eq!(signer_eligibility(&request, &sbei()), Eligible);
        for key in [MemberKeyState::Uncertified, MemberKeyState::Certified] {
            let member = MemberStanding { key, ..sbei() };
            assert_eq!(signer_eligibility(&request, &member), Eligible);
        }
    }

    #[test]
    fn an_admin_with_the_label_but_no_trustee_signs_no_certified_document() {
        for action in [
            SigningAction::GenerateReports,
            SigningAction::GenerateElectionReturns,
            SigningAction::TransmitResults,
        ] {
            let request = RequestTerms {
                action,
                ..report(SignatureCustody::ServerHeld)
            };
            assert_eq!(signer_eligibility(&request, &admin()), NoTrusteeLink);
            let uncertified = MemberStanding {
                key: MemberKeyState::Uncertified,
                ..admin()
            };
            assert_eq!(signer_eligibility(&request, &uncertified), NoTrusteeLink);
        }
    }

    #[test]
    fn a_key_with_its_certificate_needs_no_trustee_to_get_one() {
        let member = MemberStanding {
            key: MemberKeyState::Certified,
            ..admin()
        };
        assert_eq!(
            signer_eligibility(&report(SignatureCustody::ServerHeld), &member),
            Eligible
        );
    }

    #[test]
    fn a_linked_member_whose_key_gets_no_certificate_does_not_sign() {
        let member = MemberStanding {
            key: MemberKeyState::Disabled,
            ..sbei()
        };
        assert_eq!(
            signer_eligibility(&report(SignatureCustody::ServerHeld), &member),
            KeyDisabled
        );
        let open = RequestTerms {
            action: SigningAction::OpenVoting,
            ..report(SignatureCustody::ServerHeld)
        };
        assert_eq!(signer_eligibility(&open, &member), KeyDisabled);
    }

    #[test]
    fn without_the_post_label_nobody_signs() {
        let member = MemberStanding {
            in_post: false,
            ..sbei()
        };
        for custody in [SignatureCustody::ServerHeld, SignatureCustody::SignerHeld] {
            assert_eq!(signer_eligibility(&report(custody), &member), OutsidePost);
        }
    }

    #[test]
    fn a_request_that_is_not_certificate_backed_keeps_the_role_and_post_rule() {
        let open = RequestTerms {
            action: SigningAction::OpenVoting,
            ..report(SignatureCustody::ServerHeld)
        };
        assert_eq!(signer_eligibility(&open, &admin()), Eligible);
        let certificate_file = report(SignatureCustody::SignerHeld);
        assert_eq!(signer_eligibility(&certificate_file, &admin()), Eligible);
        let disabled = MemberStanding {
            key: MemberKeyState::Disabled,
            ..admin()
        };
        assert_eq!(signer_eligibility(&certificate_file, &disabled), Eligible);
        let unpermitted = MemberStanding {
            permitted: false,
            ..sbei()
        };
        assert_eq!(
            signer_eligibility(&certificate_file, &unpermitted),
            NoPermission
        );
    }

    #[test]
    fn the_requester_and_other_trustees_keep_their_rules() {
        let requester = MemberStanding {
            requester: true,
            ..sbei()
        };
        let request = report(SignatureCustody::ServerHeld);
        assert_eq!(signer_eligibility(&request, &requester), Requester);
        let allowed = RequestTerms {
            requester_signing: RequesterSigning::Allowed,
            ..request
        };
        assert_eq!(signer_eligibility(&allowed, &requester), Eligible);
        let ceremony = RequestTerms {
            action: SigningAction::ConfirmCustodyProof,
            ..request
        };
        assert_eq!(signer_eligibility(&ceremony, &sbei()), NotTheTrustee);
        let trustee = MemberStanding {
            the_trustee: true,
            ..sbei()
        };
        assert_eq!(signer_eligibility(&ceremony, &trustee), Eligible);
    }

    #[test]
    fn the_server_held_custody_follows_the_legacy_signing_page() {
        let available = ServerHeldAvailability::Available;
        for action in [SigningAction::OpenVoting, SigningAction::TransmitResults] {
            assert_eq!(
                SignatureCustody::of_legacy_request(action, available, true),
                SignatureCustody::ServerHeld
            );
        }
        let report = SigningAction::GenerateReports;
        assert_eq!(
            SignatureCustody::of_legacy_request(report, available, false),
            SignatureCustody::ServerHeld
        );
        assert_eq!(
            SignatureCustody::of_legacy_request(report, available, true),
            SignatureCustody::SignerHeld
        );
        assert_eq!(
            SignatureCustody::of_legacy_request(
                report,
                ServerHeldAvailability::NotConfigured,
                false
            ),
            SignatureCustody::SignerHeld
        );
    }

    #[test]
    fn an_ineligible_admin_is_not_counted() {
        // CANBERRA: the Chairperson signed; the Poll Clerk and the admin
        // haven't. Only the Poll Clerk can still sign.
        assert_eq!(
            completion(2, 1, [NoTrusteeLink, Eligible]),
            Completion::CanComplete
        );
        assert_eq!(
            completion(2, 1, [NoTrusteeLink, KeyDisabled]),
            Completion::CannotComplete {
                needed: 1,
                available: 0
            }
        );
    }

    #[test]
    fn leaving_out_who_may_not_sign_never_lowers_the_signatures_needed() {
        // A Post's second inspector isn't linked to a trustee: a
        // 2-signature report still needs 2, so it can't complete.
        assert_eq!(
            completion(2, 0, [Eligible, NoTrusteeLink]),
            Completion::CannotComplete {
                needed: 2,
                available: 1
            }
        );
        assert_eq!(
            completion(2, 1, std::iter::empty()),
            Completion::CannotComplete {
                needed: 1,
                available: 0
            }
        );
    }

    #[test]
    fn a_request_with_enough_eligible_signers_can_complete() {
        assert_eq!(
            completion(2, 0, [Eligible, Eligible]),
            Completion::CanComplete
        );
        assert_eq!(
            completion(2, 2, std::iter::empty()),
            Completion::CanComplete
        );
        assert_eq!(
            completion(3, 0, [Eligible, Requester, Eligible, OutsidePost]),
            Completion::CannotComplete {
                needed: 3,
                available: 2
            }
        );
    }
}
