// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
// castReceipt and ballotTracker import each other (through signers). Loading
// ballotTracker first lets it see the mocked castReceipt once it is whole.
import "../services/vitrine/ballotTracker"
import React from "react"
import {Provider} from "react-redux"
import {MemoryRouter, Route, Routes} from "react-router-dom"
import {act, render, screen, waitFor} from "@testing-library/react"
import {ThemeProvider} from "@mui/material"
import {theme} from "@sequentech/ui-essentials"
import type {IAuditableBallot} from "@sequentech/ui-core"
import type {Policy} from "@vitrine/verify"
import {clearVoterSession, store} from "../store/store"
import {
    clearAuditableBallot,
    selectAuditableBallot,
    setAuditableBallot,
} from "../store/auditableBallots/auditableBallotsSlice"
import {setReceivedBallot} from "../store/receivedBallots/receivedBallotsSlice"
import {EStageCheck} from "../services/vitrine/castReceipt"
import {groupBallotId} from "../services/vitrine/ballotId"
import {auditFragment, auditQrUrl, hexToBytes, policyHashOf} from "../services/vitrine/auditQr"
import {ETransparencyMode} from "../services/vitrine/types"
import AuditScreen from "./AuditScreen"

jest.mock("react-i18next", () => ({
    useTranslation: () => ({t: (key: string) => key, i18n: {language: "en"}}),
    Trans: () => null,
}))
jest.mock("@apollo/client/react", () => ({
    useMutation: () => [mockAudit],
    useApolloClient: () => ({}),
}))
jest.mock("../providers/SettingsContextProvider", () => ({
    SettingsContext: require("react").createContext({
        get globalSettings() {
            return mockGlobalSettings
        },
    }),
}))
// keycloak-js is an ES module jest can't load; the provider's own Keycloak is never created here.
jest.mock("keycloak-js", () => ({__esModule: true, default: jest.fn()}))
jest.mock("../hooks/useVitrinePolicy", () => ({
    useVitrinePolicy: () => mockPolicy,
}))
jest.mock("../services/BallotService", () => ({
    provideBallotService: () => ({
        hashBallot: () => "ballot-hash",
        hashMultiBallot: () => "ballot-hash",
        forgetVoterSigningKey: (...args: unknown[]) => mockForgetKey(...args),
    }),
}))
jest.mock("../services/vitrine/castReceipt", () => ({
    ...jest.requireActual("../services/vitrine/castReceipt"),
    runCastReceipt: (...args: unknown[]) => mockRunCastReceipt(...args),
}))
jest.mock("../services/vitrine/trackingId", () => ({
    trackingIdOf: () => MOCK_TRACKING_ID,
    trackingDigestHex: async () => MOCK_DIGEST,
    receivedTrackingIdOf: () => MOCK_TRACKING_ID,
    receivedShortLen: () => 8,
    receivedTrackingDigest: async () => MOCK_DIGEST,
}))
jest.mock("../services/vitrine/forward", () => ({voterForward: () => jest.fn()}))
jest.mock("../services/vitrine/voterContext", () => ({voterContextFor: jest.fn()}))
const T = "11111111-1111-4111-8111-111111111111"
const E = "22222222-2222-4222-8222-222222222222"
const EL = "33333333-3333-4333-8333-333333333333"
let mockGlobalSettings = {BALLOT_VERIFIER_URL: "https://verifier.test/", DISABLE_AUTH: false}
let mockPolicy: Policy | undefined
const mockAudit = jest.fn()
const mockForgetKey = jest.fn()
const mockRunCastReceipt = jest.fn()
const MOCK_TRACKING_ID = "FTBE-MHRX-0123-4567-89AB-CDEF-GHJK-MNPQ-RSTV-WXYZ-0123-4567-89AB"
const MOCK_DIGEST = "ab".repeat(32)
const received = {
    tenant_id: T,
    election_event_id: E,
    election_id: EL,
    ballot_id: "FTBE-MHRX",
    ballot_hash: "ballot-hash",
    voter_signing_pk: "voter-key",
    voter_ballot_signature: "signature",
    received_at: "2028-05-08T03:00:00Z",
    key_id: "box-key",
    received_signature: "receipt-signature",
}
const draw = () =>
    render(
        <ThemeProvider theme={theme}>
            <Provider store={store}>
                <MemoryRouter initialEntries={[`/tenant/${T}/event/${E}/election/${EL}/audit`]}>
                    <Routes>
                        <Route
                            path="/tenant/:tenantId/event/:eventId/election/:electionId/audit"
                            element={<AuditScreen />}
                        />
                        <Route path="*" element={<div>Ballot selection</div>} />
                    </Routes>
                </MemoryRouter>
            </Provider>
        </ThemeProvider>
    )
beforeEach(() => {
    jest.clearAllMocks()
    mockGlobalSettings = {BALLOT_VERIFIER_URL: "https://verifier.test/", DISABLE_AUTH: false}
    mockPolicy = undefined
    store.dispatch(clearVoterSession())
    store.dispatch(
        setAuditableBallot({
            electionId: EL,
            isBlankBallot: false,
            auditableBallot: {
                config: {election_event_presentation: {receipts: {policy: "signed-by-ballot-box"}}},
                ballot_hash: "ballot-hash",
                voter_signing_pk: "voter-key",
                plaintext: "private-choice-and-randomness",
            } as unknown as IAuditableBallot,
        })
    )
    store.dispatch(setReceivedBallot({electionId: EL, receivedBallot: received}))
})

test("does not expose audit data before the server irreversibly marks the received ballot audited", async () => {
    mockAudit.mockReturnValue(new Promise(() => undefined))
    draw()
    expect(screen.queryByText(/private-choice-and-randomness/)).not.toBeInTheDocument()
    expect(
        screen.queryByRole("button", {name: "auditScreen.downloadButton"})
    ).not.toBeInTheDocument()
    await waitFor(() =>
        expect(mockAudit).toHaveBeenCalledWith({
            variables: {electionId: EL, ballotId: "FTBE-MHRX"},
        })
    )
})

test("a confirmed audit drops the cast key and receipt before revealing the audit copy", async () => {
    mockAudit.mockResolvedValue({data: {audit_ballot: {ballot_id: "FTBE-MHRX", status: "audited"}}})
    draw()
    await waitFor(() => expect(mockForgetKey).toHaveBeenCalledWith(EL))
    expect(store.getState().receivedBallots[EL]).toBeUndefined()
    expect(selectAuditableBallot(EL)(store.getState())).toBeUndefined()
    expect(screen.getByText(/private-choice-and-randomness/)).toBeVisible()
})

test("a refused audit never reveals the ballot or disposes the still-usable receipt", async () => {
    mockAudit.mockRejectedValue(new Error("Already cast"))
    draw()
    await waitFor(() => expect(mockAudit).toHaveBeenCalledTimes(1))
    expect(screen.queryByText(/private-choice-and-randomness/)).not.toBeInTheDocument()
    expect(mockForgetKey).not.toHaveBeenCalled()
    expect(store.getState().receivedBallots[EL]).toEqual(received)
})

test("returning to the audit route after cast-data disposal cannot reveal the cast ballot", async () => {
    store.dispatch(clearAuditableBallot(EL))
    draw()
    expect(await screen.findByText("Ballot selection")).toBeVisible()
    expect(screen.queryByText(/private-choice-and-randomness/)).not.toBeInTheDocument()
    expect(mockAudit).not.toHaveBeenCalled()
})

test("a delayed audit acknowledgement preserves a newer ballot and its receipt", async () => {
    let acknowledge!: (value: {data: {audit_ballot: {ballot_id: string; status: string}}}) => void
    mockAudit.mockReturnValue(
        new Promise((resolve) => {
            acknowledge = resolve
        })
    )
    const view = draw()
    await waitFor(() => expect(mockAudit).toHaveBeenCalledTimes(1))
    view.unmount()
    const previous = store.getState().auditableBallots[EL]!.auditableBallot!
    store.dispatch(
        setAuditableBallot({
            electionId: EL,
            isBlankBallot: false,
            auditableBallot: {...previous, ballot_hash: "new-ballot-hash"},
        })
    )
    const newerReceipt = {...received, ballot_hash: "new-ballot-hash", ballot_id: "ABCD-EFGH"}
    store.dispatch(setReceivedBallot({electionId: EL, receivedBallot: newerReceipt}))
    await act(async () => {
        acknowledge({data: {audit_ballot: {ballot_id: "FTBE-MHRX", status: "audited"}}})
    })
    expect(selectAuditableBallot(EL)(store.getState())?.ballot_hash).toBe("new-ballot-hash")
    expect(store.getState().receivedBallots[EL]).toEqual(newerReceipt)
    expect(mockForgetKey).not.toHaveBeenCalled()
})

describe("an event that keeps a transparency log", () => {
    beforeEach(() => {
        const previous = store.getState().auditableBallots[EL]!.auditableBallot!
        store.dispatch(
            setAuditableBallot({
                electionId: EL,
                isBlankBallot: false,
                auditableBallot: {
                    ...previous,
                    config: {
                        election_event_presentation: {
                            receipts: {policy: "signed-by-ballot-box"},
                            transparency: ETransparencyMode.PUBLIC,
                        },
                    },
                } as unknown as IAuditableBallot,
            })
        )
        mockAudit.mockResolvedValue({
            data: {
                audit_ballot: {
                    ballot_id: "FTBE-MHRX",
                    status: "audited",
                    vitrine: null,
                },
            },
        })
    })
    const logs = (check: EStageCheck) =>
        mockRunCastReceipt.mockImplementation(async (options: {onChecked?: Function}) => {
            options.onChecked?.(check)
        })

    test("asks the log for the audited entry of the ballot, by its Tracking ID", async () => {
        logs(EStageCheck.CHECKED)
        draw()
        await waitFor(() => expect(mockRunCastReceipt).toHaveBeenCalledTimes(1))
        expect(mockRunCastReceipt).toHaveBeenCalledWith(
            expect.objectContaining({
                target: {
                    eventId: E,
                    electionId: EL,
                    stage: "audited",
                    ballotId: MOCK_DIGEST,
                },
                checkOnly: true,
            })
        )
    })

    const POLICY_ID = `sha256:${"cd".repeat(32)}`
    const SEED = "5e".repeat(32)
    // A policy as a parser that knows each hub's ballot verifier would give it.
    const policyWith = (hubs: Array<[string, string, string?]>): Policy =>
        ({
            id: POLICY_ID,
            hubs: new Map(
                hubs.map(([name, operator, ballotVerifier]) => [
                    name,
                    {name, operator, ...(ballotVerifier ? {ballotVerifier} : {})},
                ])
            ),
        }) as unknown as Policy
    const payload = {
        tenantId: T,
        eventId: E,
        electionId: EL,
        ballotId: hexToBytes(MOCK_DIGEST),
        seed: hexToBytes(SEED),
        policyHash: policyHashOf(POLICY_ID),
    }
    const withSeed = () => {
        const previous = store.getState().auditableBallots[EL]!
        store.dispatch(
            setAuditableBallot({
                electionId: EL,
                isBlankBallot: false,
                auditableBallot: previous.auditableBallot!,
                auditSeed: SEED,
            })
        )
    }
    const shown = async () => {
        logs(EStageCheck.CHECKED)
        const view = draw()
        await waitFor(() => expect(view.container.querySelector(".audit-check")).not.toBeNull())
        return view
    }
    const tiles = (container: HTMLElement) =>
        Array.from(container.querySelectorAll<HTMLButtonElement>(".audit-hubs button.audit-hub"))
    const qrValue = (container: HTMLElement) =>
        container.querySelector(".audit-qr .audit-same-device")?.getAttribute("href")

    test("shows the review screen's Tracking ID box, Audited, once the log holds the audit", async () => {
        const {container} = await shown()
        const box = container.querySelector(".audit-header-id .vitrine-tracking-id")
        expect(box).toHaveTextContent("vitrine.status.tag.audited")
        expect(box).not.toHaveTextContent("vitrine.status.tag.notCast")
        expect(box).toHaveTextContent(groupBallotId(MOCK_TRACKING_ID).slice(0, 9))
        expect(screen.getByRole("heading", {level: 1})).toHaveTextContent("auditScreen.check.title")
    })

    test("offers no download, encrypted ballot, verifier steps or print", async () => {
        const {container} = await shown()
        expect(screen.queryByText(/private-choice-and-randomness/)).not.toBeInTheDocument()
        expect(screen.queryByText("auditScreen.downloadButton")).not.toBeInTheDocument()
        expect(screen.queryByText("auditScreen.printButton")).not.toBeInTheDocument()
        expect(screen.queryByText("auditScreen.step2Title")).not.toBeInTheDocument()
        expect(screen.queryByText("auditScreen.bottomWarning")).not.toBeInTheDocument()
        const actions = container.querySelector(".audit-actions")!
        expect(actions.querySelectorAll("a, button")).toHaveLength(1)
        expect(screen.getByRole("link", {name: /auditScreen.voteAgain/})).toHaveAttribute(
            "href",
            `/tenant/${T}/event/${E}`
        )
    })

    test("shows the three steps, checking on another device last", async () => {
        const {container} = await shown()
        const steps = Array.from(container.querySelectorAll(".audit-steps > li"))
        expect(steps.map((step) => step.className.split(" ")[1])).toEqual([
            "audit-step-encrypted",
            "audit-step-opened",
            "audit-step-compare",
        ])
        expect(steps[1]).toHaveClass("audit-step-done")
        expect(steps[2]).toHaveAttribute("aria-current", "step")
    })

    test("never sends the ballot or its seed to the ballot box", async () => {
        withSeed()
        mockPolicy = policyWith([["h1", "hubco1", "https://h1.verify.example/"]])
        await shown()
        expect(mockAudit).toHaveBeenCalledTimes(1)
        expect(mockAudit.mock.calls[0][0].variables).toEqual({
            electionId: EL,
            ballotId: "FTBE-MHRX",
        })
        expect(JSON.stringify(mockAudit.mock.calls)).not.toContain(SEED)
    })

    test("shows the audit code for the first hub, in the QR card only", async () => {
        withSeed()
        mockPolicy = policyWith([
            ["h1", "hubco1", "https://h1.verify.example/"],
            ["h2", "hubco2", "https://h2.verify.example/check"],
            ["h3", "hubco3"],
        ])
        const spy = jest.spyOn(Math, "random").mockReturnValue(0.999)
        const {container} = await shown()
        spy.mockRestore()
        expect(container.querySelectorAll(".audit-qr")).toHaveLength(1)
        expect(container.querySelectorAll("svg.qr-code-svg")).toHaveLength(1)
        expect(qrValue(container)).toBe(auditQrUrl("https://h1.verify.example/", payload))
        expect(screen.getByText("auditScreen.check.qrTitle")).toBeVisible()
        expect(screen.getByText("auditScreen.check.weaker")).toBeVisible()
        const link = container.querySelector(".audit-same-device")!
        expect(link).toHaveAttribute("target", "_blank")
        expect(link).toHaveAttribute("rel", "noopener noreferrer")
        expect(tiles(container).map((tile) => tile.textContent)).toEqual([
            expect.stringContaining("h1"),
            expect.stringContaining("h2"),
        ])
        expect(screen.getByText("auditScreen.check.footnote")).toBeVisible()
    })

    test("choosing another hub draws the code for it", async () => {
        withSeed()
        mockPolicy = policyWith([
            ["h1", "hubco1", "https://h1.verify.example/"],
            ["h2", "hubco2", "https://h2.verify.example/check"],
        ])
        const spy = jest.spyOn(Math, "random").mockReturnValue(0.999)
        const {container} = await shown()
        spy.mockRestore()
        const [first, second] = tiles(container)
        expect(first).toHaveAttribute("aria-pressed", "true")
        await act(async () => second.click())
        expect(second).toHaveAttribute("aria-pressed", "true")
        expect(qrValue(container)).toBe(auditQrUrl("https://h2.verify.example/check/", payload))
    })

    test("puts the hubs in a random order", async () => {
        withSeed()
        mockPolicy = policyWith([
            ["h1", "hubco1", "https://h1.verify.example/"],
            ["h2", "hubco2", "https://h2.verify.example/"],
        ])
        const names = async (random: number) => {
            const spy = jest.spyOn(Math, "random").mockReturnValue(random)
            const view = await shown()
            const order = tiles(view.container).map(
                (tile) => tile.querySelector(".audit-hub-name")?.textContent
            )
            view.unmount()
            spy.mockRestore()
            return order
        }
        expect(await names(0.999)).toEqual(["h1", "h2"])
        expect(await names(0)).toEqual(["h2", "h1"])
    })

    test("saves the audit code to a file", async () => {
        withSeed()
        mockPolicy = policyWith([["h1", "hubco1", "https://h1.verify.example/"]])
        const saved: Blob[] = []
        const createObjectURL = jest.fn((blob: Blob) => {
            saved.push(blob)
            return "blob:audit"
        })
        Object.assign(URL, {createObjectURL, revokeObjectURL: jest.fn()})
        const click = jest.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (
            this: HTMLAnchorElement
        ) {
            expect(this.download).toBe(
                `ballot-audit-${groupBallotId(MOCK_TRACKING_ID).slice(0, 9)}.json`
            )
        })
        await shown()
        await act(async () => screen.getByRole("button", {name: "auditScreen.check.save"}).click())
        expect(click).toHaveBeenCalledTimes(1)
        click.mockRestore()
        const text = await new Promise<string>((resolve) => {
            const reader = new FileReader()
            reader.onload = () => resolve(String(reader.result))
            reader.readAsText(saved[0])
        })
        expect(JSON.parse(text)).toEqual({
            version: 1,
            qr: auditFragment(payload),
        })
    })

    test("falls back to the election's ballot verifier when no hub checks ballots", async () => {
        withSeed()
        mockPolicy = policyWith([["h1", "hubco1"]])
        const {container} = await shown()
        expect(tiles(container)).toHaveLength(0)
        expect(qrValue(container)).toBe(auditQrUrl("https://verifier.test/", payload))
        expect(screen.getByText("auditScreen.check.footnoteAuthority")).toBeVisible()
    })

    test("shows no code without a ballot verifier, or without the seed", async () => {
        mockGlobalSettings = {BALLOT_VERIFIER_URL: "", DISABLE_AUTH: false}
        withSeed()
        const first = await shown()
        expect(first.container.querySelector(".audit-qr")).toBeNull()
        expect(screen.getByText("auditScreen.check.noVerifier")).toBeVisible()
        first.unmount()
        mockGlobalSettings = {BALLOT_VERIFIER_URL: "https://verifier.test/", DISABLE_AUTH: false}
        mockPolicy = policyWith([["h1", "hubco1", "https://h1.verify.example/"]])
        store.dispatch(clearVoterSession())
        store.dispatch(
            setAuditableBallot({
                electionId: EL,
                isBlankBallot: false,
                auditableBallot: {
                    config: {
                        election_event_presentation: {
                            receipts: {policy: "signed-by-ballot-box"},
                            transparency: ETransparencyMode.PUBLIC,
                        },
                    },
                    ballot_hash: "ballot-hash",
                    voter_signing_pk: "voter-key",
                } as unknown as IAuditableBallot,
            })
        )
        store.dispatch(setReceivedBallot({electionId: EL, receivedBallot: received}))
        const second = await shown()
        expect(second.container.querySelector(".audit-qr")).toBeNull()
        expect(screen.getByText("auditScreen.check.noCode")).toBeVisible()
    })

    test("keeps the audit copy back when the log holds no receipt for the audited entry", async () => {
        logs(EStageCheck.FAILED)
        const {container} = draw()
        expect(await screen.findByText("auditScreen.auditUnavailable")).toBeVisible()
        expect(screen.queryByText(/private-choice-and-randomness/)).not.toBeInTheDocument()
        expect(container.querySelector(".audit-check")).toBeNull()
        // The ballot box refused nothing, but the audit is not whole: keep the receipt.
        expect(mockForgetKey).not.toHaveBeenCalled()
        expect(store.getState().receivedBallots[EL]).toEqual(received)
    })

    test("accepts the box's audit while the log has only queued the entry", async () => {
        logs(EStageCheck.WAITING)
        const {container} = draw()
        await waitFor(() => expect(mockForgetKey).toHaveBeenCalledWith(EL))
        expect(container.querySelector(".audit-check")).not.toBeNull()
    })

    test("a retry asks the log again", async () => {
        logs(EStageCheck.FAILED)
        const {container} = draw()
        const retry = await screen.findByRole("button", {name: "ballotPrivacy.retry"})
        logs(EStageCheck.CHECKED)
        await act(async () => retry.click())
        await waitFor(() => expect(mockRunCastReceipt).toHaveBeenCalledTimes(2))
        await waitFor(() => expect(container.querySelector(".audit-check")).not.toBeNull())
    })
})

test("an event with no transparency log asks the log nothing and shows no tag", async () => {
    mockAudit.mockResolvedValue({data: {audit_ballot: {ballot_id: "FTBE-MHRX", status: "audited"}}})
    const {container} = draw()
    await waitFor(() => expect(mockForgetKey).toHaveBeenCalledWith(EL))
    expect(mockRunCastReceipt).not.toHaveBeenCalled()
    expect(mockAudit).toHaveBeenCalledTimes(1)
    // No public record or hub to check on: the download is the way to audit.
    expect(container.querySelector(".audit-check")).toBeNull()
    expect(screen.getByText(/private-choice-and-randomness/)).toBeVisible()
    expect(screen.getByRole("button", {name: /auditScreen.downloadButton/})).toBeVisible()
})
