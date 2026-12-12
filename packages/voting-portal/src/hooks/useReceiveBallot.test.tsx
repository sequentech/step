// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {renderHook, waitFor} from "@testing-library/react"
import {EReceiptsPolicy} from "@sequentech/ui-core"
import type {IAuditableBallot, IReceivedBallot} from "@sequentech/ui-core"
import type {IBallotStyle} from "../store/ballotStyles/ballotStylesSlice"
import type {RootState} from "../store/store"
import {setReceivedBallot} from "../store/receivedBallots/receivedBallotsSlice"
import {EStageCheck} from "../services/vitrine/castReceipt"
import type {ITransparency} from "../services/vitrine/presentation"
import {V43, V43_ANSWER, v43Policy} from "../fixtures/vitrineV43"
import {hexToBytes} from "../services/vitrine/auditQr"
import {EReceiveBallotStatus, useReceiveBallot} from "./useReceiveBallot"

jest.mock("../providers/AuthContextProvider", () => ({
    AuthContext: jest.requireActual<typeof import("react")>("react").createContext({
        userId: "voter-1",
    }),
}))
jest.mock("react-i18next", () => ({
    useTranslation: () => ({
        t: (key: string, values?: Record<string, string>) =>
            values ? `${key} ${values.ballotId} ${values.auditableBallotHash}` : key,
    }),
}))
jest.mock("../store/hooks", () => ({
    useAppSelector: (selector: (state: RootState) => unknown) => selector(mockState),
    useAppDispatch: () => mockDispatch,
}))
jest.mock("@apollo/client/react", () => ({
    useMutation: () => [mockReceiveBallot],
    useApolloClient: () => ({}),
}))
jest.mock("../services/BallotService", () => ({
    provideBallotService: () => ({
        toHashableBallot: (ballot: IAuditableBallot) => ({single: ballot.ballot_hash}),
        toHashableMultiBallot: (ballot: IAuditableBallot) => ({multi: ballot.ballot_hash}),
        verifyReceivedBallot: (...args: unknown[]) => mockVerifyReceivedBallot(...args),
    }),
}))

jest.mock("../services/vitrine/castReceipt", () => ({
    ...jest.requireActual("../services/vitrine/castReceipt"),
    runCastReceipt: (options: unknown) => mockRunCastReceipt(options),
}))
jest.mock("../services/vitrine/trackingId", () => ({
    ...jest.requireActual("../services/vitrine/trackingId"),
    trackingIdOf: () => "FTBE-MHRX-0123-4567",
    trackingDigestHex: async () => "ab".repeat(32),
}))
jest.mock("../services/vitrine/boothCheck", () => ({
    ...jest.requireActual("../services/vitrine/boothCheck"),
    pinnedPolicy: () => mockPinned(),
}))
jest.mock("../services/vitrine/head0", () => ({
    ...jest.requireActual("../services/vitrine/head0"),
    fetchHead0: async () => mockHead0(),
}))
const mockPinned = jest.fn()
const mockHead0 = jest.fn()

const mockRunCastReceipt = jest.fn()
const mockDispatch = jest.fn()
const mockReceiveBallot = jest.fn()
const mockVerifyReceivedBallot = jest.fn()
let mockState: RootState

const BALLOT_HASH = "0123456789abcdef".repeat(4)
const BALLOT_BOX_KEY = {key_id: "fd110d301d2f077d", public_key: "ballot-box-key"}
const ANSWER = {
    ballot_id: "FTBE-MHRX",
    received_at: "2028-05-08T03:00:00.000Z",
    key_id: "fd110d301d2f077d",
    received_signature: "ballot-box-signature",
}
const RECEIVED: IReceivedBallot = {
    tenant_id: "tenant-1",
    election_event_id: "event-1",
    election_id: "election-1",
    ballot_hash: BALLOT_HASH,
    voter_signing_pk: "voter-key",
    voter_ballot_signature: "voter-signature",
    ...ANSWER,
}

// What is stored for a ballot box with no v3 answer, outside transparency.
const RECEIVED_V1 = {...RECEIVED, legacyTrackingId: "FTBE-MHRX-0123-4567"}

const ballotStyle = (policy?: EReceiptsPolicy, withKey = true): IBallotStyle =>
    ({
        id: "style-1",
        election_id: "election-1",
        election_event_id: "event-1",
        tenant_id: "tenant-1",
        ballot_eml: {
            election_event_presentation: policy ? {receipts: {policy}} : {},
            ballot_box_key: withKey ? BALLOT_BOX_KEY : undefined,
        },
    }) as IBallotStyle

const auditableBallot = (signed = true): IAuditableBallot =>
    ({
        ballot_hash: BALLOT_HASH,
        voter_signing_pk: signed ? "voter-key" : undefined,
        voter_ballot_signature: signed ? "voter-signature" : undefined,
    }) as IAuditableBallot

const receive = (
    overrides: Partial<Parameters<typeof useReceiveBallot>[0]> = {},
    policy: EReceiptsPolicy | null = EReceiptsPolicy.SIGNED_BY_BALLOT_BOX
) =>
    renderHook(() =>
        useReceiveBallot({
            ballotStyle: ballotStyle(policy ?? undefined),
            auditableBallot: auditableBallot(),
            ballotHash: BALLOT_HASH,
            isMultiContest: false,
            skip: false,
            ...overrides,
        })
    )

beforeEach(() => {
    jest.clearAllMocks()
    jest.spyOn(console, "log").mockImplementation(() => undefined)
    jest.spyOn(console, "error").mockImplementation(() => undefined)
    mockState = {receivedBallots: {}} as RootState
    mockReceiveBallot.mockResolvedValue({data: {receive_ballot: ANSWER}})
    mockVerifyReceivedBallot.mockReturnValue("FTBE-MHRX")
    mockPinned.mockReturnValue({ok: false})
    mockHead0.mockReturnValue(undefined)
})
afterEach(() => jest.restoreAllMocks())

it.each([
    ["the event has no receipts setting", null, false],
    ["receipts are disabled", EReceiptsPolicy.DISABLED, false],
    ["the ballot is a demo or has nothing to cast", EReceiptsPolicy.SIGNED_BY_BALLOT_BOX, true],
])("sends nothing at review when %s", (_, policy, skip) => {
    const {result} = receive({skip}, policy)

    expect(result.current).toMatchObject({status: EReceiveBallotStatus.NOT_REQUIRED})
    expect(mockReceiveBallot).not.toHaveBeenCalled()
})

it("sends the voter-signed ballot and stores the receipt this device has checked", async () => {
    const {result} = receive()

    expect(result.current).toMatchObject({status: EReceiveBallotStatus.PENDING})
    await waitFor(() =>
        expect(mockDispatch).toHaveBeenCalledWith(
            setReceivedBallot({electionId: "election-1", receivedBallot: RECEIVED_V1})
        )
    )
    expect(mockReceiveBallot).toHaveBeenCalledTimes(1)
    expect(mockReceiveBallot).toHaveBeenCalledWith({
        variables: {
            electionId: "election-1",
            ballotId: BALLOT_HASH,
            content: JSON.stringify({single: BALLOT_HASH}),
        },
    })
    expect(mockVerifyReceivedBallot).toHaveBeenCalledWith(BALLOT_BOX_KEY, RECEIVED)
})

it("remembers in the tab that the ballot was sent, for a reload to find", async () => {
    sessionStorage.clear()
    receive()

    await waitFor(() => expect(mockDispatch).toHaveBeenCalled())
    const saved = JSON.parse(sessionStorage.getItem("sentBallotMarker") ?? "null")
    expect(saved).toMatchObject({electionId: "election-1"})
    // The marker says a ballot was sent; it carries no key and no choices.
    expect(Object.keys(saved).sort()).toEqual(["electionId", "owner", "trackingId"])
})

it("leaves nothing in the tab when the ballot box did not receive the ballot", async () => {
    sessionStorage.clear()
    mockReceiveBallot.mockRejectedValue(new Error("Network"))
    receive()

    await waitFor(() => expect(mockReceiveBallot).toHaveBeenCalled())
    expect(sessionStorage.getItem("sentBallotMarker")).toBeNull()
})

it("checks the signature over what this device sent, not over what the answer says", async () => {
    mockReceiveBallot.mockResolvedValue({
        data: {
            receive_ballot: {
                ...ANSWER,
                ballot_hash: "another-ballot",
                election_id: "another-election",
                voter_signing_pk: "another-voter",
            },
        },
    })
    receive()

    await waitFor(() => expect(mockVerifyReceivedBallot).toHaveBeenCalledTimes(1))
    expect(mockVerifyReceivedBallot).toHaveBeenCalledWith(BALLOT_BOX_KEY, RECEIVED)
})

it("sends a multi-contest ballot in its own form", async () => {
    receive({isMultiContest: true})

    await waitFor(() => expect(mockReceiveBallot).toHaveBeenCalledTimes(1))
    expect(mockReceiveBallot.mock.calls[0][0].variables.content).toBe(
        JSON.stringify({multi: BALLOT_HASH})
    )
})

it("shows the Ballot ID of a ballot already received without sending it again", () => {
    mockState = {receivedBallots: {"election-1": RECEIVED}} as unknown as RootState
    const {result} = receive()

    expect(result.current).toMatchObject({
        status: EReceiveBallotStatus.RECEIVED,
        ballotId: "FTBE-MHRX",
    })
    expect(mockReceiveBallot).not.toHaveBeenCalled()
})

it("sends an edited ballot, whose earlier receipt names another ballot", async () => {
    mockState = {
        receivedBallots: {"election-1": {...RECEIVED, ballot_hash: "earlier-ballot"}},
    } as unknown as RootState
    const {result} = receive()

    expect(result.current).toMatchObject({status: EReceiveBallotStatus.PENDING})
    await waitFor(() => expect(mockReceiveBallot).toHaveBeenCalledTimes(1))
})

it("does not send the same ballot twice while it waits or after it fails", async () => {
    mockReceiveBallot.mockRejectedValue(new TypeError("Failed to fetch"))
    const {result, rerender} = receive()

    await waitFor(() => expect(result.current.status).toBe(EReceiveBallotStatus.FAILED))
    rerender()
    rerender()

    expect(mockReceiveBallot).toHaveBeenCalledTimes(1)
})

it("reports a network failure with the review screen's network text", async () => {
    mockReceiveBallot.mockRejectedValue(new TypeError("Failed to fetch"))
    const {result} = receive()

    await waitFor(() =>
        expect(result.current).toMatchObject({
            status: EReceiveBallotStatus.FAILED,
            errorMsg: "reviewScreen.error.NETWORK_ERROR",
        })
    )
    expect(mockDispatch).not.toHaveBeenCalled()
})

it("reports a refusal with the cast error text for its code", async () => {
    mockReceiveBallot.mockRejectedValue({
        message: "refused",
        graphQLErrors: [{extensions: {code: "CheckStatusFailed"}}],
    })
    const {result} = receive()

    await waitFor(() =>
        expect(result.current.errorMsg).toBe("reviewScreen.error.CAST_VOTE_CheckStatusFailed")
    )
})

it("reports an answer without a receipt as data that could not be fetched", async () => {
    mockReceiveBallot.mockResolvedValue({data: {receive_ballot: null}})
    const {result} = receive()

    await waitFor(() =>
        expect(result.current.errorMsg).toBe("reviewScreen.error.UNABLE_TO_FETCH_DATA")
    )
    expect(mockVerifyReceivedBallot).not.toHaveBeenCalled()
})

it("refuses a receipt the published ballot box key did not sign", async () => {
    mockVerifyReceivedBallot.mockImplementation(() => {
        throw new Error("The ballot box signature does not verify")
    })
    const {result} = receive()

    await waitFor(() =>
        expect(result.current).toMatchObject({
            status: EReceiveBallotStatus.FAILED,
            errorMsg: `reviewScreen.error.INCONSISTENT_HASH FTBE-MHRX ${BALLOT_HASH}`,
        })
    )
    expect(mockDispatch).not.toHaveBeenCalled()
})

it.each([
    [
        "the ballot style publishes no ballot box key",
        {ballotStyle: ballotStyle(EReceiptsPolicy.SIGNED_BY_BALLOT_BOX, false)},
    ],
    ["the ballot carries no voter signature", {auditableBallot: auditableBallot(false)}],
])("cannot receive a ballot when %s", async (_, overrides) => {
    const {result} = receive(overrides)

    await waitFor(() =>
        expect(result.current).toMatchObject({
            status: EReceiveBallotStatus.FAILED,
            errorMsg: "reviewScreen.error.CAST_VOTE",
        })
    )
    expect(mockReceiveBallot).not.toHaveBeenCalled()
})

it("waits for the ballot before sending anything", () => {
    const {result} = receive({auditableBallot: undefined, ballotHash: undefined})

    expect(result.current).toMatchObject({status: EReceiveBallotStatus.PENDING})
    expect(mockReceiveBallot).not.toHaveBeenCalled()
})

describe("with transparency on", () => {
    const transparency = {mode: "public"} as ITransparency
    const VITRINE = {kind: "receipt", text: "tlog-proof", reason: null}
    const checked = (check: EStageCheck) =>
        mockRunCastReceipt.mockImplementation(
            async (o: {onChecked: (check: EStageCheck) => void}) => o.onChecked(check)
        )
    const received = () =>
        expect(mockDispatch).toHaveBeenCalledWith(
            setReceivedBallot({electionId: "election-1", receivedBallot: RECEIVED})
        )

    beforeEach(() => {
        // A sealed policy without a VRF key: a ballot box with no v3 answer
        // keeps the v1 Tracking ID.
        mockPinned.mockReturnValue({ok: true, policy: v43Policy(false)})
        mockReceiveBallot.mockResolvedValue({
            data: {receive_ballot: {...ANSWER, vitrine: VITRINE}},
        })
    })

    it("checks the log's receipt for the received stage before the ballot can be cast", async () => {
        checked(EStageCheck.CHECKED)
        const {result} = receive({transparency})

        await waitFor(() =>
            expect(mockDispatch).toHaveBeenCalledWith(
                setReceivedBallot({
                    electionId: "election-1",
                    receivedBallot: {...RECEIVED, legacyTrackingId: "FTBE-MHRX-0123-4567"},
                })
            )
        )
        expect(mockRunCastReceipt).toHaveBeenCalledTimes(1)
        expect(mockRunCastReceipt.mock.calls[0][0]).toMatchObject({
            cast: VITRINE,
            target: {
                eventId: "event-1",
                electionId: "election-1",
                stage: "received",
                ballotId: "ab".repeat(32),
            },
            transparency,
        })
        expect(mockRunCastReceipt.mock.calls[0][0]).not.toHaveProperty("checkOnly")
        expect(result.current.trackingId).toBe("FTBE-MHRX-0123-4567")
    })

    it("falls back to the ballot box's signature while the log has only queued the entry", async () => {
        checked(EStageCheck.WAITING)
        const {result} = receive({transparency})

        await waitFor(() => expect(result.current.trackingId).toBe("FTBE-MHRX-0123-4567"))
    })

    it("shows no code and asks no log when no sealed policy is pinned", async () => {
        mockPinned.mockReturnValue({ok: false})
        const {result} = receive({transparency})

        await waitFor(() =>
            expect(result.current.errorMsg).toBe("reviewScreen.error.trackingUnchecked")
        )
        expect(result.current.trackingId).toBeUndefined()
        expect(result.current.trackingProblem).toBe("unpinned")
        expect(mockRunCastReceipt).not.toHaveBeenCalled()
    })

    it("does not store a ballot whose receipt does not check", async () => {
        checked(EStageCheck.FAILED)
        const {result} = receive({transparency})

        await waitFor(() =>
            expect(result.current).toMatchObject({
                status: EReceiveBallotStatus.FAILED,
                errorMsg: "reviewScreen.error.NOT_RECEIVED",
            })
        )
        expect(mockDispatch).not.toHaveBeenCalled()
    })

    it("asks nothing of the log when the event keeps no transparency log", async () => {
        const {result} = receive({transparency: {mode: "disabled"} as ITransparency})

        await waitFor(() =>
            expect(mockDispatch).toHaveBeenCalledWith(
                setReceivedBallot({
                    electionId: "election-1",
                    receivedBallot: {...RECEIVED, legacyTrackingId: "FTBE-MHRX-0123-4567"},
                })
            )
        )
        expect(mockRunCastReceipt).not.toHaveBeenCalled()
        expect(result.current.status).toBe(EReceiveBallotStatus.PENDING)
    })
})

describe("Tracking ID v3", () => {
    const transparency = {mode: "public"} as ITransparency
    const VITRINE = {kind: "receipt", text: "tlog-proof", reason: null}
    // The head this device sent is the one the ballot box answered with, so
    // no consistency proof is needed (see "another head0" below).
    const HEAD0 = {
        note: "example.org/ballots\n1234\n...\n",
        checkpoint: {origin: V43.origin, size: V43.headSize, root: hexToBytes(V43.headRootHex)},
    }
    const v3 = (answer = V43_ANSWER) =>
        receive({
            transparency,
            ballotHash: V43.ballotHash,
            ballotStyle: {
                ...ballotStyle(EReceiptsPolicy.SIGNED_BY_BALLOT_BOX),
                election_event_id: V43.eventId,
                election_id: V43.electionId,
            } as IBallotStyle,
            auditableBallot: {
                ballot_hash: V43.ballotHash,
                voter_signing_pk: V43.voterKeyDerB64,
                voter_ballot_signature: "voter-signature",
            } as IAuditableBallot,
        })

    // The device's clock is the vector's: head0 is fresh then.
    beforeEach(() => {
        jest.spyOn(Date, "now").mockReturnValue(V43.receivedAcceptedAt * 1000)
    })
    afterEach(() => {
        jest.restoreAllMocks()
    })

    beforeEach(() => {
        mockPinned.mockReturnValue({ok: true, policy: v43Policy()})
        mockHead0.mockReturnValue(HEAD0)
        mockRunCastReceipt.mockImplementation(
            async (o: {onChecked: (check: EStageCheck) => void}) => o.onChecked(EStageCheck.CHECKED)
        )
        mockReceiveBallot.mockResolvedValue({
            data: {receive_ballot: {...ANSWER, vitrine: VITRINE, tracking: V43_ANSWER}},
        })
    })

    it("shows no code until the answer checks, then the checked one", async () => {
        const {result} = v3()

        // Review must not show a code before this device has checked it.
        expect(result.current.trackingId).toBeUndefined()
        await waitFor(() => expect(mockRunCastReceipt).toHaveBeenCalledTimes(1))
        expect(mockReceiveBallot.mock.calls[0][0].variables).toMatchObject({head0: HEAD0.note})
        const stored = mockDispatch.mock.calls
            .map(([action]) => action)
            .find((action) => action.type === setReceivedBallot.type)
        expect(stored.payload.receivedBallot.tracking).toMatchObject({
            trackingId: V43.trackingId,
            shortLen: 8,
            digest: V43.idHex,
        })
        // The log's received entry is looked up by the v3 ID, with the
        // ballots/v3 tail and head0's signed note for the chain.
        expect(mockRunCastReceipt.mock.calls[0][0].target).toMatchObject({
            stage: "received",
            ballotId: V43.idHex,
            tail: {
                commit: V43.commitHex,
                vrfProof: V43.proofHex,
                headSize: "1234",
                headNote: V43.headNote,
            },
        })
        await waitFor(() => expect(result.current.trackingId).toBe(V43.trackingId))
        expect(result.current.shortLen).toBe(8)
    })

    it("shows no code when the box answers another head0 the log doesn't prove extends the sent one", async () => {
        // An older head this device sent; the answer's (1234) is newer, and
        // the fixture policy names no log URL to ask for the proof.
        mockHead0.mockReturnValue({
            note: "example.org/ballots\n1000\n...\n",
            checkpoint: {origin: V43.origin, size: BigInt(1000), root: new Uint8Array(32)},
        })
        const {result} = v3()

        expect(await problemOf(result)).toBe("head-unproven")
        expect(result.current.trackingId).toBeUndefined()
        expect(mockRunCastReceipt).not.toHaveBeenCalled()
    })

    it("sends the same ballot again on tracking-unavailable, then shows the checked code", async () => {
        const unavailable = Object.assign(new Error("no Tracking ID yet"), {
            graphQLErrors: [{extensions: {code: "tracking-unavailable"}}],
        })
        mockReceiveBallot.mockReset()
        mockReceiveBallot
            .mockRejectedValueOnce(unavailable)
            .mockResolvedValue({
                data: {receive_ballot: {...ANSWER, vitrine: VITRINE, tracking: V43_ANSWER}},
            })
        const {result} = v3()

        await waitFor(() => expect(result.current.trackingId).toBe(V43.trackingId), {
            timeout: 5000,
        })
        expect(mockReceiveBallot).toHaveBeenCalledTimes(2)
        expect(mockReceiveBallot.mock.calls[1][0].variables).toEqual(
            mockReceiveBallot.mock.calls[0][0].variables
        )
    })

    it("asks the voter to try again when tracking-unavailable persists", async () => {
        const unavailable = Object.assign(new Error("no Tracking ID yet"), {
            graphQLErrors: [{extensions: {code: "tracking-unavailable"}}],
        })
        mockReceiveBallot.mockReset()
        mockReceiveBallot.mockRejectedValue(unavailable)
        const {result} = v3()

        await waitFor(
            () => expect(result.current.errorMsg).toBe("reviewScreen.error.trackingUnavailable"),
            {timeout: 8000}
        )
        expect(mockReceiveBallot).toHaveBeenCalledTimes(3)
        expect(result.current.trackingId).toBeUndefined()
    })

    it("sends no head0 when the device has none", async () => {
        mockHead0.mockReturnValue(undefined)
        v3()

        await waitFor(() => expect(mockReceiveBallot).toHaveBeenCalledTimes(1))
        expect(mockReceiveBallot.mock.calls[0][0].variables).not.toHaveProperty("head0")
    })

    it("shows no code when the answer does not check, and leaves the ballot castable", async () => {
        mockReceiveBallot.mockResolvedValue({
            data: {
                receive_ballot: {
                    ...ANSWER,
                    vitrine: VITRINE,
                    tracking: {...V43_ANSWER, vrf_proof: `${V43.proofHex.slice(0, -2)}00`},
                },
            },
        })
        const {result} = v3()

        await waitFor(() =>
            expect(result.current.errorMsg).toBe("reviewScreen.error.trackingUnchecked")
        )
        expect(result.current.trackingId).toBeUndefined()
        expect(result.current.trackingProblem).toBe("proof")
        // The received ballot is kept, so the cast can go ahead, unchecked.
        const stored = mockDispatch.mock.calls
            .map(([action]) => action)
            .find((action) => action.type === setReceivedBallot.type)
        expect(stored.payload.receivedBallot).toMatchObject({trackingProblem: "proof"})
        expect(stored.payload.receivedBallot.tracking).toBeUndefined()
        expect(mockRunCastReceipt).not.toHaveBeenCalled()
    })
    const problemOf = async (result: {current: {errorMsg?: string; trackingProblem?: string}}) => {
        await waitFor(() =>
            expect(result.current.errorMsg).toBe("reviewScreen.error.trackingUnchecked")
        )
        return result.current.trackingProblem
    }

    it("shows no code, not the v1 one, when the policy has a VRF key and the answer has none", async () => {
        mockReceiveBallot.mockResolvedValue({
            data: {receive_ballot: {...ANSWER, vitrine: VITRINE, tracking: null}},
        })
        const {result} = v3()

        expect(await problemOf(result)).toBe("missing")
        expect(result.current.trackingId).toBeUndefined()
        const stored = mockDispatch.mock.calls
            .map(([action]) => action)
            .find((action) => action.type === setReceivedBallot.type)
        expect(stored.payload.receivedBallot.legacyTrackingId).toBeUndefined()
        expect(mockRunCastReceipt).not.toHaveBeenCalled()
    })

    it("shows no code when transparency is on and no policy is pinned to check the proof with", async () => {
        mockPinned.mockReturnValue({ok: false})
        const {result} = v3()

        expect(await problemOf(result)).toBe("unpinned")
        expect(result.current.trackingId).toBeUndefined()
    })

    it("shows no code for a v3 answer under a policy without a VRF key", async () => {
        mockPinned.mockReturnValue({ok: true, policy: v43Policy(false)})
        const {result} = v3()

        expect(await problemOf(result)).toBe("no-vrf-key")
        expect(result.current.trackingId).toBeUndefined()
    })

    it("shows no code after a remount for a received ballot with neither a checked nor a v1 code", () => {
        mockState = {
            receivedBallots: {
                [V43.electionId]: {...RECEIVED, ballot_hash: V43.ballotHash},
            },
        } as unknown as RootState
        const {result} = v3()

        expect(result.current.status).toBe(EReceiveBallotStatus.RECEIVED)
        expect(result.current.trackingId).toBeUndefined()
        expect(mockReceiveBallot).not.toHaveBeenCalled()
    })
})
