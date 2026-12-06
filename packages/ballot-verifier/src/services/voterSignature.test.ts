// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {
    IAuditableMultiBallot,
    IAuditableSingleBallot,
    IVoterCredentialIssuer,
} from "@sequentech/ui-core"
import {
    credentialBallot,
    multiContestBallot,
    singleContestBallot,
} from "../__mocks__/auditableBallots"
import {EBallotEncoding} from "./ballotCiphertextVerification"
import {
    EVoterSignatureCheck,
    EVoterSignatureRequirement,
    checkVoterSignature,
} from "./voterSignature"

const {SIGNATURE_AND_CREDENTIAL, WHEN_PRESENT} = EVoterSignatureRequirement

type VoterSignatureField = "voter_signing_pk" | "voter_ballot_signature" | "voter_credential"

const without = (
    ballot: IAuditableSingleBallot,
    ...fields: VoterSignatureField[]
): IAuditableSingleBallot => {
    const copy = {...ballot}
    fields.forEach((field) => delete copy[field])
    return copy
}

const service = ({
    signature = (): boolean | null => true,
    credential = (): boolean => true,
}: {signature?: () => boolean | null; credential?: () => boolean} = {}) => ({
    verifyBallotSignature: jest.fn(signature),
    verifyMultiBallotSignature: jest.fn(signature),
    verifyVoterCredential: jest.fn(credential),
})

const check = (
    ballotService: ReturnType<typeof service>,
    ballot: IAuditableSingleBallot,
    requirement: EVoterSignatureRequirement,
    ballotStyle = ballot.config
) =>
    checkVoterSignature(
        ballotService,
        ballot,
        ballotStyle,
        ballot.ballot_hash,
        EBallotEncoding.SINGLE_CONTEST,
        requirement
    )

beforeEach(() => jest.spyOn(console, "log").mockImplementation(() => undefined))
afterEach(() => jest.restoreAllMocks())

describe("checkVoterSignature", () => {
    it("lets an unsigned ballot through when the event does not require a signature", () => {
        const ballotService = service()
        const ballot = without(
            credentialBallot().ballot,
            "voter_signing_pk",
            "voter_ballot_signature",
            "voter_credential"
        )

        expect(check(ballotService, ballot, WHEN_PRESENT)).toBe(EVoterSignatureCheck.UNSIGNED)
        expect(ballotService.verifyBallotSignature).not.toHaveBeenCalled()
        expect(ballotService.verifyVoterCredential).not.toHaveBeenCalled()
    })

    it.each<[string, VoterSignatureField[]]>([
        ["the signing key", ["voter_signing_pk"]],
        ["the signature", ["voter_ballot_signature"]],
        ["the credential", ["voter_credential"]],
        ["all of them", ["voter_signing_pk", "voter_ballot_signature", "voter_credential"]],
    ])("reports a required ballot without %s as missing", (_missing, fields) => {
        const ballotService = service()

        expect(
            check(
                ballotService,
                without(credentialBallot().ballot, ...fields),
                SIGNATURE_AND_CREDENTIAL
            )
        ).toBe(EVoterSignatureCheck.MISSING)
        expect(ballotService.verifyBallotSignature).not.toHaveBeenCalled()
        expect(ballotService.verifyVoterCredential).not.toHaveBeenCalled()
    })

    it("rejects a credential on a ballot that no key signed", () => {
        const ballotService = service()
        const ballot = without(
            credentialBallot().ballot,
            "voter_signing_pk",
            "voter_ballot_signature"
        )

        expect(check(ballotService, ballot, WHEN_PRESENT)).toBe(EVoterSignatureCheck.INVALID)
        expect(ballotService.verifyVoterCredential).not.toHaveBeenCalled()
    })

    it("accepts a valid signature without a credential as signed", () => {
        const ballotService = service()
        const {ballot} = singleContestBallot()

        expect(check(ballotService, ballot, WHEN_PRESENT)).toBe(EVoterSignatureCheck.SIGNED)
        expect(ballotService.verifyBallotSignature).toHaveBeenCalledWith(
            ballot.ballot_hash,
            ballot.config.election_id,
            ballot
        )
        expect(ballotService.verifyVoterCredential).not.toHaveBeenCalled()
    })

    it("checks the credential against the issuer of the published ballot style", () => {
        const ballotService = service()
        const {ballot} = credentialBallot()
        const publishedIssuer: IVoterCredentialIssuer = {
            key_id: "voter-credential/published-issuer",
            key_version: 2,
            public_key: "published-issuer-public-key",
        }
        const ballotStyle = {...ballot.config, voter_credential_issuer: publishedIssuer}

        expect(check(ballotService, ballot, SIGNATURE_AND_CREDENTIAL, ballotStyle)).toBe(
            EVoterSignatureCheck.CREDENTIALED
        )
        expect(ballotService.verifyVoterCredential).toHaveBeenCalledWith(
            ballot.voter_credential,
            publishedIssuer,
            ballotStyle.tenant_id,
            ballotStyle.election_event_id,
            ballot.voter_signing_pk
        )
    })

    it("checks a multi-contest ballot's signature with the multi-contest binding", () => {
        const ballotService = service()
        const ballot: IAuditableMultiBallot = multiContestBallot().ballot

        expect(
            checkVoterSignature(
                ballotService,
                ballot,
                ballot.config,
                ballot.ballot_hash,
                EBallotEncoding.MULTI_CONTEST,
                WHEN_PRESENT
            )
        ).toBe(EVoterSignatureCheck.SIGNED)
        expect(ballotService.verifyMultiBallotSignature).toHaveBeenCalledWith(
            ballot.ballot_hash,
            ballot.config.election_id,
            ballot
        )
        expect(ballotService.verifyBallotSignature).not.toHaveBeenCalled()
    })

    it.each<[string, () => boolean | null]>([
        ["does not verify", () => false],
        ["cannot be checked", () => null],
        [
            "is malformed",
            () => {
                throw "Error verifying the ballot signature"
            },
        ],
    ])("rejects a ballot whose signature %s", (_reason, signature) => {
        const ballotService = service({signature})

        expect(check(ballotService, credentialBallot().ballot, SIGNATURE_AND_CREDENTIAL)).toBe(
            EVoterSignatureCheck.INVALID
        )
        expect(ballotService.verifyVoterCredential).not.toHaveBeenCalled()
    })

    it.each<[string, () => boolean]>([
        ["does not verify", () => false],
        [
            "is malformed",
            () => {
                throw "Error verifying the voter credential"
            },
        ],
    ])("rejects a ballot whose credential %s", (_reason, credential) => {
        expect(
            check(service({credential}), credentialBallot().ballot, SIGNATURE_AND_CREDENTIAL)
        ).toBe(EVoterSignatureCheck.INVALID)
    })

    it("rejects a credential when the published ballot style names no issuer", () => {
        const ballotService = service()
        const {ballot} = credentialBallot()
        const ballotStyle = {...ballot.config, voter_credential_issuer: undefined}

        expect(check(ballotService, ballot, WHEN_PRESENT, ballotStyle)).toBe(
            EVoterSignatureCheck.INVALID
        )
        expect(ballotService.verifyVoterCredential).not.toHaveBeenCalled()
    })
})
