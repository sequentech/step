// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {renderHook, waitFor} from "@testing-library/react"
import {EVoterSigningPolicy} from "@sequentech/ui-core"
import type {IAuditableBallot, IVoterCredential} from "@sequentech/ui-core"
import type {IBallotStyle} from "../store/ballotStyles/ballotStylesSlice"
import {setBallotVoterSignature} from "../store/auditableBallots/auditableBallotsSlice"
import {EVoterCredentialStatus, useVoterCredential} from "./useVoterCredential"

jest.mock("react-i18next", () => ({
    useTranslation: () => ({t: (key: string) => key}),
}))
jest.mock("../store/hooks", () => ({
    useAppDispatch: () => mockDispatch,
}))
jest.mock("@apollo/client/react", () => ({
    useMutation: () => [mockIssueVoterCredential],
}))
jest.mock("../services/BrowserVoterKey", () => ({
    browserVoterKey: (...args: unknown[]) => mockBrowserVoterKey(...args),
    signWithBrowserVoterKey: (...args: unknown[]) => mockSignWithBrowserVoterKey(...args),
}))
jest.mock("../services/BallotService", () => ({
    provideBallotService: () => ({
        ballotVoterSigningBytes: (...args: unknown[]) => mockSigningBytes("single", ...args),
        multiBallotVoterSigningBytes: (...args: unknown[]) => mockSigningBytes("multi", ...args),
        verifyVoterCredential: (...args: unknown[]) => mockVerifyVoterCredential(...args),
    }),
}))

const mockDispatch = jest.fn()
const mockIssueVoterCredential = jest.fn()
const mockBrowserVoterKey = jest.fn()
const mockSignWithBrowserVoterKey = jest.fn()
const mockSigningBytes = jest.fn()
const mockVerifyVoterCredential = jest.fn()

const BALLOT_HASH = "0123456789abcdef".repeat(4)
const ISSUER = {key_id: "voter-credential/issuer", key_version: 1, public_key: "issuer-key"}
const CREDENTIAL: IVoterCredential = {
    statement: {
        tenant_id: "tenant-1",
        election_event_id: "event-1",
        voter_subject: "subject",
        voter_signing_pk: "voter-key",
        issued_at: 1_800_000_000,
        expires_at: 1_800_001_800,
        issuer_key_id: "voter-credential/issuer",
        issuer_key_version: 1,
    },
    signature: "issuer-signature",
}

const ballotStyle = (
    policy: EVoterSigningPolicy = EVoterSigningPolicy.WITH_CREDENTIAL,
    issuer: typeof ISSUER | null = ISSUER
): IBallotStyle =>
    ({
        id: "style-1",
        election_id: "election-1",
        election_event_id: "event-1",
        tenant_id: "tenant-1",
        ballot_eml: {
            election_event_presentation: {voter_signing_policy: policy},
            voter_credential_issuer: issuer ?? undefined,
        },
    }) as IBallotStyle

const BALLOT = {ballot_hash: BALLOT_HASH} as IAuditableBallot

const sign = (overrides: Partial<Parameters<typeof useVoterCredential>[0]> = {}) =>
    renderHook((props: Partial<Parameters<typeof useVoterCredential>[0]>) =>
        useVoterCredential({
            ballotStyle: ballotStyle(),
            auditableBallot: BALLOT,
            ballotHash: BALLOT_HASH,
            isMultiContest: false,
            skip: false,
            ...overrides,
            ...props,
        })
    )

beforeEach(() => {
    jest.clearAllMocks()
    jest.spyOn(console, "log").mockImplementation(() => undefined)
    jest.spyOn(console, "error").mockImplementation(() => undefined)
    mockBrowserVoterKey.mockResolvedValue("voter-key")
    mockSigningBytes.mockReturnValue("Ynl0ZXM=")
    mockSignWithBrowserVoterKey.mockResolvedValue("voter-signature")
    mockIssueVoterCredential.mockResolvedValue({
        data: {issue_voter_credential: {voter_credential: CREDENTIAL}},
    })
    mockVerifyVoterCredential.mockReturnValue(true)
})
afterEach(() => jest.restoreAllMocks())

it.each([
    ["the event's voters sign with a key of the page", EVoterSigningPolicy.WITH_SIGNATURE, false],
    ["the event's voters do not sign", EVoterSigningPolicy.NO_SIGNATURE, false],
    ["the ballot is a demo or has nothing to cast", EVoterSigningPolicy.WITH_CREDENTIAL, true],
])("asks for no credential when %s", (_, policy, skip) => {
    const {result} = sign({ballotStyle: ballotStyle(policy), skip})

    expect(result.current).toEqual({status: EVoterCredentialStatus.NOT_REQUIRED})
    expect(mockBrowserVoterKey).not.toHaveBeenCalled()
    expect(mockIssueVoterCredential).not.toHaveBeenCalled()
})

it("signs the ballot with the browser's key and adds a credential it has checked", async () => {
    const {result} = sign()

    expect(result.current).toEqual({status: EVoterCredentialStatus.PENDING})
    await waitFor(() =>
        expect(mockDispatch).toHaveBeenCalledWith(
            setBallotVoterSignature({
                electionId: "election-1",
                ballotHash: BALLOT_HASH,
                voterSigningPk: "voter-key",
                voterBallotSignature: "voter-signature",
                voterCredential: CREDENTIAL,
            })
        )
    )
    expect(mockBrowserVoterKey).toHaveBeenCalledWith("election-1")
    expect(mockSigningBytes).toHaveBeenCalledWith("single", BALLOT_HASH, "election-1", BALLOT)
    expect(mockSignWithBrowserVoterKey).toHaveBeenCalledWith("election-1", "voter-key", "Ynl0ZXM=")
    expect(mockIssueVoterCredential).toHaveBeenCalledWith({
        variables: {electionId: "election-1", voterSigningPk: "voter-key"},
    })
    expect(mockVerifyVoterCredential).toHaveBeenCalledWith(
        CREDENTIAL,
        ISSUER,
        "tenant-1",
        "event-1",
        "voter-key"
    )
})

it("signs what a multi-contest ballot's signature covers", async () => {
    sign({isMultiContest: true})

    await waitFor(() => expect(mockDispatch).toHaveBeenCalledTimes(1))
    expect(mockSigningBytes).toHaveBeenCalledWith("multi", BALLOT_HASH, "election-1", BALLOT)
})

it("reports a ballot that carries its signature and credential as signed", () => {
    const signed = {
        ...BALLOT,
        voter_signing_pk: "voter-key",
        voter_ballot_signature: "voter-signature",
        voter_credential: CREDENTIAL,
    }
    const {result} = sign({auditableBallot: signed})

    expect(result.current).toEqual({status: EVoterCredentialStatus.SIGNED})
    expect(mockBrowserVoterKey).not.toHaveBeenCalled()
})

it("signs each ballot once", async () => {
    const {rerender} = sign()
    await waitFor(() => expect(mockDispatch).toHaveBeenCalledTimes(1))
    rerender({})

    expect(mockIssueVoterCredential).toHaveBeenCalledTimes(1)
})

it.each([
    [
        "the credential cannot be fetched",
        () => mockIssueVoterCredential.mockResolvedValue({error: new Error("down")}),
        "reviewScreen.error.UNABLE_TO_FETCH_DATA",
    ],
    [
        "the credential does not verify",
        () =>
            mockVerifyVoterCredential.mockImplementation(() => {
                throw new Error("bad signature")
            }),
        "reviewScreen.error.CAST_VOTE",
    ],
    [
        "the browser cannot sign",
        () => mockSignWithBrowserVoterKey.mockRejectedValue(new Error("no key")),
        "reviewScreen.error.CAST_VOTE",
    ],
])("keeps the ballot unsigned when %s", async (_, breakIt, errorMsg) => {
    breakIt()
    const {result} = sign()

    await waitFor(() =>
        expect(result.current).toEqual({status: EVoterCredentialStatus.FAILED, errorMsg})
    )
    expect(mockDispatch).not.toHaveBeenCalled()
})

it("keeps the ballot unsigned when the ballot style publishes no issuer", async () => {
    const {result} = sign({
        ballotStyle: ballotStyle(EVoterSigningPolicy.WITH_CREDENTIAL, null),
    })

    await waitFor(() =>
        expect(result.current).toEqual({
            status: EVoterCredentialStatus.FAILED,
            errorMsg: "reviewScreen.error.CAST_VOTE",
        })
    )
    expect(mockVerifyVoterCredential).not.toHaveBeenCalled()
    expect(mockDispatch).not.toHaveBeenCalled()
})
