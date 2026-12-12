// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// Where the review screen puts the box that shows the ballot's ID (design
// boards Review and PhoneReview): in the title row, after the steps, for an
// event that keeps a transparency log; as before for one that doesn't.

import React from "react"
import {fireEvent, render, screen, waitFor, within} from "@testing-library/react"
import {Provider} from "react-redux"
import {ThemeProvider} from "@mui/material/styles"
import {createMemoryRouter, RouterProvider} from "react-router-dom"
import {
    EConsolidatedReportPolicy,
    EReceiptsPolicy,
    EVotingPortalAuditButtonCfg,
} from "@sequentech/ui-core"
import type {IAuditableBallot, IContest, IElection} from "@sequentech/ui-core"
import {BallotEngineProvider} from "@sequentech/ui-essentials"
import {anEngine} from "../../../ui-essentials/src/testing/ballot"
import theme from "../../../ui-essentials/src/services/theme"
import {ELECTION_WITH_INVALID} from "../fixtures/election"
import {RootState, store} from "../store/store"
import {ETransparencyMode} from "../services/vitrine/types"
import {
    clearBallotSent,
    markBallotSent,
    readBallotSent,
} from "../store/receivedBallots/sentBallotMarker"
import {v43Policy} from "../fixtures/vitrineV43"
import {ReviewScreen} from "./ReviewScreen"

jest.mock("react-i18next", () => ({
    Trans: ({i18nKey}: {i18nKey: string}) => i18nKey,
    useTranslation: () => ({t: (key: string) => key, i18n: {language: "en"}}),
}))
jest.mock("@sequentech/ui-core", () => ({
    ...jest.requireActual("@sequentech/ui-core"),
    ...jest.requireActual("../../../ui-core/src/types/ElectionEventPresentation"),
    ...jest.requireActual("../../../ui-core/src/services/acclamation"),
    sortContestList: (contests?: IContest[]) => contests ?? [],
    hashBallot: () => mockBallotId,
    hashMultiBallot: () => mockBallotId,
}))
jest.mock("@sequentech/ui-essentials", () => ({
    ...jest.requireActual("../../../ui-essentials/src/index"),
    Question: ({question}: {question: IContest}) => <h2>{question.name}</h2>,
}))
jest.mock("../store/hooks", () => ({
    useAppSelector: (selector: (state: RootState) => unknown) => selector(mockState),
    useAppDispatch: () => jest.fn(),
}))
jest.mock("../providers/AuthContextProvider", () => ({
    AuthContext: jest.requireActual<typeof React>("react").createContext({
        userId: "voter-1",
        logout: jest.fn(),
        isKiosk: () => false,
        isGoldUser: () => false,
        reauthWithGold: jest.fn(),
    }),
}))
jest.mock("../providers/SettingsContextProvider", () => ({
    SettingsContext: jest.requireActual<typeof React>("react").createContext({
        globalSettings: {
            get DISABLE_AUTH() {
                return mockDisableAuth
            },
        },
    }),
}))
// The event's pinned policy, for the real useReceiveBallot.
jest.mock("../services/vitrine/boothCheck", () => ({
    ...jest.requireActual("../services/vitrine/boothCheck"),
    pinnedPolicy: () => mockPinned(),
}))
let mockDisableAuth = true
const mockPinned = jest.fn(() => ({ok: false}) as unknown)
jest.mock("../services/BallotService", () => ({
    provideBallotService: () => ({
        interpretContestSelection: () => [],
        interpretMultiContestSelection: () => [],
        hashBallot: () => mockBallotId,
        hashMultiBallot: () => mockBallotId,
        decodeAuditableBallot: () => undefined,
        decodeAuditableMultiBallot: () => undefined,
        toHashableBallot: () => ({}),
        toHashableMultiBallot: () => ({}),
    }),
}))
jest.mock("../hooks/root-back-link", () => ({useRootBackLink: () => "/chooser"}))
jest.mock("../components/Stepper", () => ({
    __esModule: true,
    default: () => <ol className="stepper-mock" />,
}))
jest.mock("@apollo/client/react", () => ({
    useMutation: () => [jest.fn()],
    useApolloClient: () => ({}),
    useQuery: () => ({data: undefined, startPolling: jest.fn(), stopPolling: jest.fn()}),
}))

jest.mock("../hooks/useReceiveBallot", () => {
    const actual = jest.requireActual("../hooks/useReceiveBallot")
    return {
        ...actual,
        useReceiveBallot: (options: unknown) => mockReceipt ?? actual.useReceiveBallot(options),
    }
})

let mockReceipt: Record<string, unknown> | undefined
let mockState: RootState
const mockBallotId = "0123456789abcdef".repeat(4)

const setUpState = ({
    auditButtonCfg,
    transparency,
    isFullyAcclaimed = false,
}: {
    auditButtonCfg?: EVotingPortalAuditButtonCfg
    transparency?: ETransparencyMode
    isFullyAcclaimed?: boolean
} = {}) => {
    const ballotEml = structuredClone(ELECTION_WITH_INVALID)
    ballotEml.election_id = "election-1"
    ballotEml.election_presentation = {
        audit_button_cfg: auditButtonCfg,
        consolidated_report_policy: EConsolidatedReportPolicy.DO_NOT_GENERATE,
    }
    ballotEml.election_event_presentation = {
        ...ballotEml.election_event_presentation,
        ...(transparency ? {transparency} : {}),
    } as typeof ballotEml.election_event_presentation
    ballotEml.contests = ballotEml.contests.slice(0, 1).map((contest) => ({
        ...contest,
        is_acclaimed: isFullyAcclaimed,
    }))
    mockState = {
        ...store.getState(),
        elections: {
            "election-1": {
                ...ballotEml,
                id: "election-1",
                image_document_id: "",
                presentation: ballotEml.election_presentation,
            } as IElection,
        },
        ballotStyles: {
            "election-1": {
                id: "election-1",
                election_id: "election-1",
                election_event_id: "event-1",
                tenant_id: "tenant-1",
                ballot_eml: ballotEml,
                created_at: "",
                last_updated_at: "",
            },
        },
        ballotSelections: {"election-1": []},
        auditableBallots: {
            "election-1": {
                auditableBallot: {config: ballotEml, ballot_hash: mockBallotId} as IAuditableBallot,
                isBlankBallot: false,
            },
        },
    }
}

const renderReview = () => {
    const router = createMemoryRouter(
        [
            {
                path: "/tenant/:tenantId/event/:eventId/election/:electionId/*",
                element: <ReviewScreen />,
                action: () => null,
            },
        ],
        {initialEntries: ["/tenant/tenant-1/event/event-1/election/election-1/review?preview=true"]}
    )
    return {
        router,
        ...render(
            <Provider store={store}>
                <ThemeProvider theme={theme}>
                    <BallotEngineProvider engine={anEngine()}>
                        <RouterProvider router={router} />
                    </BallotEngineProvider>
                </ThemeProvider>
            </Provider>
        ),
    }
}

const trackingIdBox = (container: HTMLElement) => container.querySelector(".vitrine-hash-container")
const classicBox = (container: HTMLElement) =>
    container.querySelector(".hash-container:not(.vitrine-hash-container)")

describe("an event that keeps a transparency log", () => {
    beforeEach(() => setUpState({transparency: ETransparencyMode.PUBLIC}))

    it("puts the Tracking ID box in the title row, after the steps", () => {
        const {container} = renderReview()
        const header = container.querySelector(".review-header")!
        const [steps, title, id] = Array.from(header.children)
        expect(steps.className).toContain("review-header-steps")
        expect(steps.querySelector(".stepper-mock")).not.toBeNull()
        expect(title.className).toContain("review-header-title")
        expect(title.querySelector("h1.screen-title")).not.toBeNull()
        expect(id.className).toContain("review-header-id")
        expect(id.querySelector(".vitrine-hash-container")).not.toBeNull()
        expect(classicBox(container)).toBeNull()
    })

    it("shows the box once, with the tag of a ballot not cast", () => {
        const {container} = renderReview()
        expect(container.querySelectorAll(".vitrine-hash-container")).toHaveLength(1)
        expect(screen.getAllByRole("button", {name: /^vitrine.status.aria/})).toHaveLength(1)
        expect(container.querySelector(".status-tag")?.textContent).toBe(
            "vitrine.status.tag.notCast"
        )
        expect(container.querySelector(".vitrine-short-ballot-id")?.textContent).toBe("0123-4567")
    })

    it("opens the help about the Tracking ID from the box", () => {
        renderReview()
        fireEvent.click(screen.getByRole("button", {name: "reviewScreen.ballotIdHelpDialog.title"}))
        const dialog = screen.getByRole("dialog")
        expect(within(dialog).getByText("reviewScreen.ballotIdHelpDialog.cancel")).toBeTruthy()
    })

    it("shows the audit button in the help about the Tracking ID, when it is set to", () => {
        setUpState({
            transparency: ETransparencyMode.PUBLIC,
            auditButtonCfg: EVotingPortalAuditButtonCfg.SHOW_IN_HELP,
        })
        const {container} = renderReview()
        expect(container.querySelector(".audit-button")).toBeNull()
        fireEvent.click(screen.getByRole("button", {name: "reviewScreen.ballotIdHelpDialog.title"}))
        expect(
            within(screen.getByRole("dialog")).getByText("reviewScreen.auditButton")
        ).toBeTruthy()
    })

    it.each([
        ["the audit button is hidden", {auditButtonCfg: EVotingPortalAuditButtonCfg.NOT_SHOW}],
        ["every contest was decided by acclamation", {isFullyAcclaimed: true}],
    ])("shows no box, and keeps the steps and the title as they were, when %s", (_name, setUp) => {
        setUpState({transparency: ETransparencyMode.PUBLIC, ...setUp})
        const {container} = renderReview()
        expect(trackingIdBox(container)).toBeNull()
        expect(classicBox(container)).toBeNull()
        expect(container.querySelector(".review-header")).toBeNull()
        expect(container.querySelector(".stepper-box .stepper-mock")).not.toBeNull()
        expect(container.querySelector("h1.screen-title")).not.toBeNull()
    })
})

describe("Tracking ID v3 at review", () => {
    beforeEach(() => setUpState({transparency: ETransparencyMode.PUBLIC}))
    afterEach(() => {
        mockReceipt = undefined
    })
    const V3_ID = "DWJY-KC3J-2K0Y-XC4F-C4DY-M7MD-GCHJ-CNY0-KT3H-PN74-YCXH-5RDM-FE90"

    it("shows no code before this device has checked it, only that it is coming", () => {
        mockReceipt = {status: "pending"}
        const {container} = renderReview()
        const box = trackingIdBox(container)!
        expect(box.querySelector(".tracking-id-pending")).toHaveTextContent(
            "vitrine.ballotId.pending"
        )
        expect(box.querySelector(".vitrine-short-ballot-id")).toBeNull()
        expect(box.textContent).not.toContain("0123")
        expect(screen.queryByRole("button", {name: /^vitrine.status.aria/})).toBeNull()
    })

    it("shows the checked code, at the length the answer gives", () => {
        mockReceipt = {status: "received", ballotId: "FTBE-MHRX", trackingId: V3_ID, shortLen: 12}
        const {container} = renderReview()
        expect(container.querySelector(".tracking-id-pending")).toBeNull()
        expect(container.querySelector(".vitrine-short-ballot-id")?.textContent).toBe(
            "DWJY-KC3J-2K0Y"
        )
    })

    it("shows no code, and says why, when the answer did not check", () => {
        mockReceipt = {
            status: "received",
            ballotId: "FTBE-MHRX",
            trackingProblem: "proof",
            errorMsg: "reviewScreen.error.trackingUnchecked",
        }
        const {container} = renderReview()
        expect(container.querySelector(".tracking-id-none")).toHaveTextContent(
            "vitrine.ballotId.none"
        )
        expect(container.querySelector(".vitrine-short-ballot-id")).toBeNull()
        expect(screen.getByText("reviewScreen.error.trackingUnchecked")).toBeTruthy()
    })

    it.each([
        ["pending", {status: "pending"}],
        ["checked", {status: "received", ballotId: "FTBE-MHRX", trackingId: V3_ID, shortLen: 8}],
    ])("draws no QR code (%s)", (_name, receipt) => {
        mockReceipt = receipt
        const {container} = renderReview()
        expect(container.querySelector("svg.qr-code-svg")).toBeNull()
        expect(container.querySelector(".audit-qr")).toBeNull()
        expect(container.querySelector("canvas")).toBeNull()
    })
})

// The real useReceiveBallot: nothing is mocked between the screen and the
// hook's decision; the ballot box is never reached.
describe("the code at review, from the real hook", () => {
    const withReceipts = (policy?: EReceiptsPolicy) => {
        setUpState({transparency: ETransparencyMode.PUBLIC})
        const style = mockState.ballotStyles["election-1"]!
        style.ballot_eml.election_event_presentation = {
            ...style.ballot_eml.election_event_presentation,
            ...(policy ? {receipts: {policy}} : {}),
        } as typeof style.ballot_eml.election_event_presentation
    }
    beforeEach(() => {
        mockReceipt = undefined
        mockDisableAuth = false
    })
    afterEach(() => {
        mockDisableAuth = true
        mockPinned.mockReset()
        mockPinned.mockImplementation(() => ({ok: false}))
    })

    const noCode = async (container: HTMLElement) => {
        await waitFor(() =>
            expect(container.querySelector(".tracking-id-none")).toHaveTextContent(
                "vitrine.ballotId.none"
            )
        )
        expect(container.querySelector(".vitrine-short-ballot-id")).toBeNull()
        expect(trackingIdBox(container)?.textContent).not.toContain("0123")
        expect(container.querySelector("svg.qr-code-svg")).toBeNull()
    }

    it("shows no code before this device has checked the ballot box's answer", async () => {
        withReceipts(EReceiptsPolicy.SIGNED_BY_BALLOT_BOX)
        mockPinned.mockImplementation(() => ({ok: true, policy: v43Policy()}))
        const {container} = renderReview()
        const box = trackingIdBox(container)!
        expect(box.querySelector(".vitrine-short-ballot-id")).toBeNull()
        expect(box.textContent).not.toContain("0123")
        expect(container.querySelector("svg.qr-code-svg")).toBeNull()
    })

    it("shows no code for a ballot cast with no receipt under a policy with a VRF key", async () => {
        withReceipts()
        mockPinned.mockImplementation(() => ({ok: true, policy: v43Policy()}))
        const {container} = renderReview()
        await noCode(container)
    })

    it("shows no code for a ballot cast with no receipt under no pinned policy", async () => {
        withReceipts()
        const {container} = renderReview()
        await noCode(container)
    })

    it("reads a ballot cast with no receipt by its hash under a policy without a VRF key", async () => {
        withReceipts()
        mockPinned.mockImplementation(() => ({ok: true, policy: v43Policy(false)}))
        const {container} = renderReview()
        await waitFor(() =>
            expect(container.querySelector(".vitrine-short-ballot-id")?.textContent).toBe(
                "0123-4567"
            )
        )
    })
})

describe("Audit ballot in the status dialog of the Tracking ID box", () => {
    const openStatus = () =>
        fireEvent.click(screen.getByRole("button", {name: /^vitrine.status.aria/}))
    const auditButton = () =>
        within(screen.getByRole("dialog")).queryByRole("button", {name: "vitrine.status.audit"})

    it.each([
        ["SHOW", EVotingPortalAuditButtonCfg.SHOW],
        ["SHOW_IN_HELP", EVotingPortalAuditButtonCfg.SHOW_IN_HELP],
    ])("is offered when the audit button is %s", (_name, auditButtonCfg) => {
        setUpState({transparency: ETransparencyMode.PUBLIC, auditButtonCfg})
        renderReview()
        openStatus()
        expect(auditButton()).not.toBeNull()
    })

    it.each([
        ["NOT_SHOW", {auditButtonCfg: EVotingPortalAuditButtonCfg.NOT_SHOW}],
        ["every contest is acclaimed", {isFullyAcclaimed: true}],
    ])("is not offered when %s, as there is no box to open it from", (_name, setUp) => {
        setUpState({transparency: ETransparencyMode.PUBLIC, ...setUp})
        renderReview()
        expect(screen.queryByRole("button", {name: /^vitrine.status.aria/})).toBeNull()
    })

    it.each([
        ["SHOW", EVotingPortalAuditButtonCfg.SHOW],
        ["SHOW_IN_HELP", EVotingPortalAuditButtonCfg.SHOW_IN_HELP],
    ])(
        "closes the dialog and opens the audit help when the audit button is %s",
        async (_name, auditButtonCfg) => {
            setUpState({transparency: ETransparencyMode.PUBLIC, auditButtonCfg})
            renderReview()
            openStatus()
            fireEvent.click(auditButton()!)
            expect(await screen.findByText("reviewScreen.auditConfirm.title")).toBeTruthy()
            expect(screen.queryByText("reviewScreen.auditBallotHelpDialog.title")).toBeNull()
            expect(screen.queryByRole("dialog", {name: "vitrine.status.title"})).toBeNull()
        }
    )

    const confirmAudit = async () => {
        setUpState({transparency: ETransparencyMode.PUBLIC})
        const view = renderReview()
        openStatus()
        fireEvent.click(auditButton()!)
        return {...view, confirm: await screen.findByRole("dialog", {name: /auditConfirm.title/})}
    }

    it("goes to the audit screen when the voter confirms the audit", async () => {
        const {router, confirm} = await confirmAudit()
        fireEvent.click(
            within(confirm).getByRole("button", {name: "reviewScreen.auditConfirm.audit"})
        )
        expect(router.state.location.pathname).toMatch(/\/audit$/)
    })

    it("stays on the review screen when the voter cancels the audit", async () => {
        const {router, confirm} = await confirmAudit()
        fireEvent.click(
            within(confirm).getByRole("button", {name: "reviewScreen.auditConfirm.cancel"})
        )
        expect(router.state.location.pathname).toMatch(/\/review$/)
    })
})

describe("an event that keeps no transparency log", () => {
    beforeEach(() => setUpState())

    it("keeps the portal's own box above the steps", () => {
        const {container} = renderReview()
        const box = classicBox(container)!
        const steps = container.querySelector(".stepper-box")!
        expect(box).not.toBeNull()
        expect(box.compareDocumentPosition(steps) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
        expect(container.querySelector(".review-header")).toBeNull()
        expect(trackingIdBox(container)).toBeNull()
        expect(screen.queryByRole("button", {name: /^vitrine.status.aria/})).toBeNull()
        expect(container.querySelector(".status-tag")).toBeNull()
    })

    it("still copies the whole ID, and says so", () => {
        renderReview()
        expect(screen.getByRole("button", {name: "reviewScreen.copyBallotId"})).toBeTruthy()
    })
})

describe("a page reloaded after the ballot was sent", () => {
    const owner = {tenantId: "tenant-1", eventId: "event-1", userId: "voter-1"}
    const sent = (override: Partial<Parameters<typeof markBallotSent>[0]> = {}) =>
        markBallotSent({owner, electionId: "election-1", trackingId: "FTBE-MHRX", ...override})
    // The one-time key and the ballot only lived in memory, so nothing is left to cast.
    const afterReload = () => {
        setUpState({transparency: ETransparencyMode.PUBLIC})
        mockState = {...mockState, auditableBallots: {}}
    }
    beforeEach(() => clearBallotSent())
    afterAll(() => clearBallotSent())

    it("says the ballot was not cast, and why", () => {
        afterReload()
        sent()
        const {container} = renderReview()
        expect(container.querySelector(".review-reloaded-title")?.textContent).toBe(
            "reviewScreen.reloaded.title"
        )
        expect(screen.getByText("reviewScreen.reloaded.text")).toBeTruthy()
        expect(screen.getByRole("alert")).toBeTruthy()
        expect(screen.queryByRole("button", {name: "reviewScreen.castBallotButton"})).toBeNull()
    })

    it("takes the voter back to the ballot, and the notice does not come back", () => {
        afterReload()
        sent()
        const {router} = renderReview()
        fireEvent.click(screen.getByRole("button", {name: "reviewScreen.reloaded.back"}))
        expect(router.state.location.pathname).toBe(
            "/tenant/tenant-1/event/event-1/election/election-1/vote"
        )
        expect(router.state.location.search).toBe("?preview=true")
        expect(readBallotSent(owner, "election-1")).toBeUndefined()
        expect(screen.queryByText("reviewScreen.reloaded.text")).toBeNull()
    })

    it.each([
        ["no ballot was sent", () => undefined],
        ["the ballot sent was another voter's", () => sent({owner: {...owner, userId: "voter-2"}})],
        ["the ballot sent was for another election", () => sent({electionId: "election-2"})],
    ])("shows no notice when %s", (_name, mark) => {
        afterReload()
        mark()
        renderReview()
        expect(screen.queryByText("reviewScreen.reloaded.text")).toBeNull()
    })

    it("shows no notice while a ballot is under review, whatever was sent before", () => {
        setUpState({transparency: ETransparencyMode.PUBLIC})
        sent()
        const {container} = renderReview()
        expect(screen.queryByText("reviewScreen.reloaded.text")).toBeNull()
        expect(trackingIdBox(container)).not.toBeNull()
    })
})
