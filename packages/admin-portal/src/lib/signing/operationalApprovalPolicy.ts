// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import buildProfile from "./localInitializeProfile.json"
import {ServerHeldSigningAvailability} from "./api"
import {isId} from "./operationalGoldReturn"
import type {ISignedView} from "./request"
import {
    DocumentKind,
    SIGNING_ACTIONS,
    SigningAction,
    type ISigningRequest,
    type ISigningRequestPanel,
} from "./types"

/** Check the subject displayed by the real canonical-payload reviewer. */
export function reviewedInitializePost(
    request: Pick<ISigningRequest, "action" | "election_id" | "subject">,
    review: ISignedView | null
) {
    return (
        review !== null &&
        request.action === SigningAction.InitializeVoting &&
        isId(request.election_id) &&
        review.payload.election_id === request.election_id &&
        review.payload.action === request.action &&
        isId(review.subject.publication_id) &&
        review.subject.publication_id === request.subject.publication_id
    )
}

/** Keycloak user IDs are opaque, including federated IDs; never rewrite or substitute them. */
export const isVoterAccountId = (id: unknown): id is string =>
    typeof id === "string" && id.trim().length > 0

/** These are the same voter, initiation, actor and Post the server will settle. */
export function reviewedManualVerification(request: ISigningRequest, review: ISignedView | null) {
    return (
        review !== null &&
        request.action === SigningAction.AuthorizeManualVerification &&
        review.payload.action === request.action &&
        isId(request.election_id) &&
        review.payload.election_id === request.election_id &&
        review.subject.post_id === request.election_id &&
        isId(review.subject.area_id) &&
        isVoterAccountId(review.subject.voter_id) &&
        isId(review.subject.initiation_id) &&
        !!request.requested_by &&
        review.payload.requested_by === request.requested_by &&
        review.subject.requester_id === request.requested_by &&
        review.subject.voter_id === request.subject.voter_id &&
        review.subject.initiation_id === request.subject.initiation_id &&
        review.subject.post_id === request.subject.post_id &&
        review.subject.area_id === request.subject.area_id &&
        review.subject.requester_id === request.subject.requester_id
    )
}

/** The extended demo reuses the canonical reviewer and never a certificate prompt. */
export function reviewedDirectAction(request: ISigningRequest, review: ISignedView | null) {
    if (review === null || review.payload.action !== request.action) return false
    // Not offered through the direct HSM path (the server refuses it too).
    if (request.action === SigningAction.PublishDesign) return false
    if (request.action === SigningAction.InitializeVoting) {
        return reviewedInitializePost(request, review)
    }
    if (request.action === SigningAction.AuthorizeManualVerification) {
        return reviewedManualVerification(request, review)
    }
    if (request.action === SigningAction.ApproveConfiguration) {
        return isId(review.subject.ballot_publication_id)
    }
    if (
        request.action === SigningAction.ConfirmCustodyProof ||
        request.action === SigningAction.ContributeCustodyProof
    ) {
        return isId(request.trustee_id) && request.trustee_id === review.subject.trustee_id
    }
    const info = SIGNING_ACTIONS[request.action]
    if (!info || !isId(request.election_id)) return false
    if (info.document === DocumentKind.NoDocument) return true
    return (
        typeof request.document_sha256 === "string" &&
        /^[a-f0-9]{64}$/.test(request.document_sha256) &&
        request.document_sha256 === review.documentSha256
    )
}

/** Baked into the independently built demo Portal, not a setting or API value. */
export const directHsmApprovalBuild = () => buildProfile.profile === "comelec-demo-direct-hsm"

/**
 * Design Publish's write, for a caller with the publish write permission. The
 * direct HSM build has no route for it (its server refuses the request before
 * one exists), so there it stays a read-only design review.
 */
export const designPublishOffered = (canWritePublish: boolean) =>
    canWritePublish && !directHsmApprovalBuild()

export const signingExperience = (
    mode: unknown,
    action: string
): "legacy" | "managed" | "direct" | "unavailable" => {
    if (mode === "hsm-demo-raw" && action === SigningAction.InitializeVoting) return "direct"
    if (
        mode === "hsm-demo-direct-action" &&
        action !== SigningAction.PublishDesign &&
        Object.values(SigningAction).some((id) => id === action)
    )
        return "direct"
    if (directHsmApprovalBuild()) return "unavailable"
    if (mode === "legacy-p12") return "legacy"
    return mode === "hsm-required" && action === SigningAction.InitializeVoting
        ? "managed"
        : "unavailable"
}

/** The panel's signing experiences: the policy's, or a server-held signature. */
export type PanelSigningExperience = ReturnType<typeof signingExperience> | "server-held"

/**
 * Where the server holds signers' keys, an action signs with the signer's key
 * instead of a certificate file; with a document, the key signs its SHA-256,
 * and a transmission's EML as well. A PDF that a certificate already signed
 * keeps the certificate file: one PDF carries one kind of signature.
 */
export const withServerHeldSigning = (
    experience: ReturnType<typeof signingExperience>,
    panel: Pick<ISigningRequestPanel, "request" | "signers">,
    availability: ServerHeldSigningAvailability | null
): PanelSigningExperience => {
    const known = Object.values(SigningAction).find((id) => id === panel.request.action)
    const document = known ? SIGNING_ACTIONS[known].document : null
    const signsWithKey =
        document === DocumentKind.NoDocument ||
        document === DocumentKind.Eml ||
        (document === DocumentKind.Pdf &&
            !panel.signers.some((signer) => !!signer.signed_at && !signer.member_key_id))
    return experience === "legacy" &&
        availability === ServerHeldSigningAvailability.Available &&
        signsWithKey
        ? "server-held"
        : experience
}

export const approvalControl = (phase: string, reviewed: boolean): "set-up" | "approve" | null => {
    if (phase === "setup-required" || phase === "setup-retry-available") return "set-up"
    return phase === "challenge-available" && reviewed ? "approve" : null
}
