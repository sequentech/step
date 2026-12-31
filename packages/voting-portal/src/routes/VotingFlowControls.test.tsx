// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {CombinedGraphQLErrors} from "@apollo/client/errors"
import React from "react"
import {act, fireEvent, render, screen, waitFor, within} from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import {ThemeProvider} from "@mui/material/styles"
import {createMemoryRouter, RouterProvider} from "react-router-dom"
import {
    ECastVoteGoldLevelPolicy,
    EConsolidatedReportPolicy,
    EScreenCapturePolicy,
    EUnderVotePolicy,
    EVotingPortalAuditButtonCfg,
} from "@sequentech/ui-core"
import type {
    BallotSelection,
    IAuditableBallot,
    IContest,
    IDecodedVoteContest,
    IElection,
    IElectionEventPresentation,
    IVotingScreenBackPolicy,
} from "@sequentech/ui-core"
import theme from "../../../ui-essentials/src/services/theme"
import {ELECTION_WITH_INVALID} from "../fixtures/election"
import {RootState, store, clearVoterSession} from "../store/store"
import {setBallotStyle} from "../store/ballotStyles/ballotStylesSlice"
import {clearIsVoted} from "../store/extra/extraSlice"
import confirmationScreenDataReducer, {
    setConfirmationScreenData,
} from "../store/castVotes/confirmationScreenDataSlice"
import {
    BALLOT_DATA_EXPIRATION_KEY,
    BALLOT_DATA_KEY,
    BALLOT_LOCATOR_KEY,
    SessionBallotData,
} from "../store/castVotes/sessionBallotData"
import {EReceiveBallotStatus} from "../hooks/useReceiveBallot"
import type {IReceiveBallotState} from "../hooks/useReceiveBallot"
import {EVoterCredentialStatus} from "../hooks/useVoterCredential"
import type {IVoterCredentialState} from "../hooks/useVoterCredential"
import VotingScreen from "./VotingScreen"
import StartScreen from "./StartScreen"
import AuditScreen from "./AuditScreen"
import {ReviewScreen} from "./ReviewScreen"
import ConfirmationScreen from "./ConfirmationScreen"
import SupportMaterialsScreen from "./SupportMaterialsScreen"
import PublishedBallot from "./PublishedBallot"
import auditableBallotsReducer, {
    EBallotAuditStatus,
} from "../store/auditableBallots/auditableBallotsSlice"

jest.mock("react-i18next", () => ({
    Trans: ({i18nKey}: {i18nKey: string}) => i18nKey,
    useTranslation: () => ({
        t: (key: string, values?: {ballotId?: string}) =>
            key === "reviewScreen.error.INCONSISTENT_HASH" && mockEmptyHashTranslation
                ? ""
                : key === "ballotHash"
                  ? `Ballot ID: ${values?.ballotId?.slice(0, 8)}`
                  : key,
        i18n: {language: "en"},
    }),
}))
jest.mock("@sequentech/ui-core", () => ({
    ...jest.requireActual("@sequentech/ui-core"),
    ...jest.requireActual("../../../ui-core/src/types/ElectionEventPresentation"),
    ...jest.requireActual("../../../ui-core/src/services/acclamation"),
    getDefaultVotingScreenBackPolicy: () => "election-selection-screen",
    check_voting_not_allowed_next_bool: () => false,
    check_voting_error_dialog_bool: () => false,
    sortContestList: (contests?: IContest[]) => contests ?? [],
    hashBallot: () => "0123456789abcdef".repeat(4),
    hashMultiBallot: () => "0123456789abcdef".repeat(4),
}))
jest.mock("@sequentech/ui-essentials", () => ({
    // ElectionConfigService re-exports the shared presentation helpers.
    ...jest.requireActual("../../../ui-essentials/src/ballot/presentation"),
    PageLimit: jest.requireActual("../../../ui-essentials/src/components/PageLimit/PageLimit")
        .default,
    Icon: jest.requireActual("../../../ui-essentials/src/components/Icon/Icon").default,
    IconButton: jest.requireActual("../../../ui-essentials/src/components/IconButton/IconButton")
        .default,
    DecorativeIconBox: jest.requireActual(
        "../../../ui-essentials/src/components/Icon/DecorativeIconBox"
    ).default,
    VisuallyHidden: jest.requireActual(
        "../../../ui-essentials/src/components/VisuallyHidden/VisuallyHidden"
    ).default,
    ...jest.requireActual("../../../ui-essentials/src/components/ActionsRow/ActionsRow"),
    ...jest.requireActual("../../../ui-essentials/src/ballot/BallotScreenLayout"),
    ...jest.requireActual("../../../ui-essentials/src/ballot/BallotActions"),
    ...jest.requireActual("../../../ui-essentials/src/ballot/StartLayout"),
    ...jest.requireActual("../../../ui-essentials/src/ballot/ReviewLayout"),
    ...jest.requireActual("../../../ui-essentials/src/ballot/ReviewActions"),
    ...jest.requireActual("../../../ui-essentials/src/ballot/ConfirmationLayout"),
    ...jest.requireActual("../../../ui-essentials/src/ballot/ConfirmationActions"),
    ...jest.requireActual("../../../ui-essentials/src/ballot/SupportMaterialsLayout"),
    BallotSlatesProvider: jest.requireActual("../../../ui-essentials/src/ballot/slates")
        .BallotSlatesProvider,
    Question: ({question}: {question: IContest}) => (
        <h2 id={`contest-${question.id}-title`}>{question.name}</h2>
    ),
    contestTitleId: (contestId: string) => `contest-${contestId}-title`,
    BallotHash: jest.requireActual("../../../ui-essentials/src/components/BallotHash/BallotHash")
        .default,
    BallotHashCopyButton: jest.requireActual(
        "../../../ui-essentials/src/components/BallotHash/BallotHash"
    ).BallotHashCopyButton,
    theme: jest.requireActual("../../../ui-essentials/src/services/theme").default,
    // Only which dialog is open and its two answers, so a test can see one open
    // without its content.
    Dialog: ({
        open,
        className,
        ok,
        cancel,
        handleClose,
    }: {
        open: boolean
        className?: string
        ok?: string
        cancel?: string
        handleClose: (value: boolean) => void
    }) =>
        open ? (
            <div className={className} data-testid="open-dialog">
                {cancel ? <button onClick={() => handleClose(false)}>{cancel}</button> : null}
                {ok ? <button onClick={() => handleClose(true)}>{ok}</button> : null}
            </div>
        ) : null,
    WarnBox: jest.requireActual("../../../ui-essentials/src/components/WarnBox/WarnBox").default,
    EWarnBoxAnnouncement: jest.requireActual(
        "../../../ui-essentials/src/components/WarnBox/WarnBox"
    ).EWarnBoxAnnouncement,
    InfoDataBox: jest.requireActual("../../../ui-essentials/src/components/InfoDataBox/InfoDataBox")
        .default,
    QRCode: jest.requireActual("../../../ui-essentials/src/components/QRCode/QRCode").default,
}))
jest.mock("../store/hooks", () => ({
    useAppSelector: (selector: (state: RootState) => unknown) => selector(mockState),
    useAppDispatch: () => mockDispatch,
}))
jest.mock("react-redux", () => ({
    ...jest.requireActual("react-redux"),
    useStore: () => ({getState: () => mockState}),
}))
jest.mock("../providers/AuthContextProvider", () => ({
    AuthContext: jest.requireActual<typeof React>("react").createContext({
        get userId() {
            return mockUserId
        },
        logout: (...args: unknown[]) => mockLogout(...args),
        isKiosk: () => mockIsKiosk,
        isGoldUser: () => mockIsGoldUser,
        reauthWithGold: (url: string) => mockReauthWithGold(url),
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
jest.mock("../services/BallotService", () => ({
    provideBallotService: () => ({
        interpretContestSelection: () => mockInterpretSelection(),
        interpretMultiContestSelection: () => mockInterpretSelection(),
        hashBallot: () => "0123456789abcdef".repeat(4),
        hashMultiBallot: () => "0123456789abcdef".repeat(4),
        toHashableBallot: () => ({}),
        toHashableMultiBallot: () => ({}),
        decodeAuditableBallot: () => mockDecodeBallot(),
        decodeAuditableMultiBallot: () => mockDecodeBallot(),
        forgetVoterSigningKey: (...args: unknown[]) => mockForgetVoterSigningKey(...args),
    }),
}))
jest.mock("../hooks/useEncryptBallotForReview", () => ({
    useEncryptBallotForReview: () => ({encryptAndStoreBallot: jest.fn()}),
}))
// Audit admission has its own connected-store tests; this suite checks screen controls.
jest.mock("../hooks/useAuditBallot", () => ({
    useAuditBallot: () => ({ready: true, loading: false, error: false, retry: jest.fn()}),
}))
jest.mock("../hooks/useReceiveBallot", () => ({
    ...jest.requireActual("../hooks/useReceiveBallot"),
    useReceiveBallot: (params: unknown) => {
        mockReceiveBallotParams(params)
        return mockReceiveBallotState
    },
}))
jest.mock("../hooks/useVoterCredential", () => ({
    ...jest.requireActual("../hooks/useVoterCredential"),
    useVoterCredential: () => mockVoterCredentialState,
}))
jest.mock("../hooks/useCastReceivedBallot", () => ({
    signReceivedCast: (...args: unknown[]) => mockSignReceivedCast(...args),
    useCastReceivedBallot: () => mockCastReceivedBallot,
}))
jest.mock("../hooks/root-back-link", () => ({
    useRootBackLink: () => "/tenant/tenant-1/event/event-1/election-chooser",
}))
jest.mock("../hooks/public-document-url", () => ({
    useGetPublicDocumentUrl: () => ({getDocumentUrl: jest.fn()}),
}))
// The layouts render the shared Question by relative import.
jest.mock("../../../ui-essentials/src/ballot/Question", () => ({
    Question: ({question}: {question: IContest}) => (
        <h2 id={`contest-${question.id}-title`}>{question.name}</h2>
    ),
}))
jest.mock("../components/Stepper", () => ({__esModule: true, default: () => null}))
jest.mock("../components/SupportMaterial/SupportMaterial", () => ({SupportMaterial: () => null}))
jest.mock("../hooks/useVoterContext", () => ({useVoterContext: () => mockVoterContext}))
jest.mock("@apollo/client/react", () => ({
    useMutation: () => [mockInsertCastVote],
    useQuery: (_query: unknown, options?: {variables?: Record<string, unknown>}) => ({
        data:
            options?.variables && "documentId" in options.variables
                ? undefined
                : mockElectionQueryData,
        startPolling: jest.fn(),
        stopPolling: jest.fn(),
    }),
}))

const mockDispatch = jest.fn()
const mockLogout = jest.fn()
let mockIsKiosk = false
let mockVoterContext: any = {loading: false}
const mockReauthWithGold = jest.fn()
const mockInsertCastVote = jest.fn()
const mockReceiveBallotParams = jest.fn()
const mockSignReceivedCast = jest.fn()
const mockCastReceivedBallot = jest.fn()
const mockForgetVoterSigningKey = jest.fn()
let mockReceiveBallotState: IReceiveBallotState
let mockVoterCredentialState: IVoterCredentialState
const routeAction = jest.fn(() => null)
let mockEmptyHashTranslation = false
let mockUserId = "voter-1"
let mockIsGoldUser = false
let mockDisableAuth = true
const mockDecodeBallot = jest.fn<BallotSelection | null | undefined, []>()
const mockInterpretSelection = jest.fn<BallotSelection, []>()
let mockDecodedContests: Array<IDecodedVoteContest> = []
let mockElectionQueryData:
    | {
          sequent_backend_election: Array<{
              id: string
              presentation: IElection["presentation"]
              status: {voting_status: string}
          }>
      }
    | undefined
let mockState: RootState
const BALLOT_ID = "0123456789abcdef".repeat(4)
const ELECTION_PATH = "/tenant/tenant-1/event/event-1/election/election-1"
const CAST_VOTE_RESULT = {data: {insert_cast_vote: {id: "cast-vote-1"}}}

const setUpState = ({
    auditButtonCfg,
    backPolicy,
    isFullyAcclaimed = false,
    storedConfirmation = false,
}: {
    auditButtonCfg?: EVotingPortalAuditButtonCfg
    backPolicy?: IVotingScreenBackPolicy
    isFullyAcclaimed?: boolean
    storedConfirmation?: boolean
} = {}) => {
    const ballotEml = structuredClone(ELECTION_WITH_INVALID)
    ballotEml.election_id = "election-1"
    ballotEml.election_presentation = {
        audit_button_cfg: auditButtonCfg,
        consolidated_report_policy: EConsolidatedReportPolicy.DO_NOT_GENERATE,
    }
    ballotEml.contests = ["First contest", "Second contest"].map((name, index) => ({
        ...ballotEml.contests[0],
        id: `contest-${index}`,
        name,
        is_acclaimed: isFullyAcclaimed,
        presentation: {pagination_policy: `page-${index}`},
    }))
    mockState = {
        ...store.getState(),
        elections: storedConfirmation
            ? {}
            : {
                  "election-1": {
                      ...ballotEml,
                      id: "election-1",
                      image_document_id: "",
                      presentation: {
                          ...ballotEml.election_presentation,
                          voting_screen_back_policy: backPolicy,
                      },
                  } as IElection,
              },
        ballotStyles: storedConfirmation
            ? {}
            : {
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
        auditableBallots: storedConfirmation
            ? {}
            : {
                  "election-1": {
                      auditableBallot: {
                          config: ballotEml,
                          ballot_hash: BALLOT_ID,
                      } as IAuditableBallot,
                      isBlankBallot: false,
                  },
              },
        confirmationScreenData: storedConfirmation
            ? {
                  "election-1": {ballotId: BALLOT_ID, isDemo: true},
              }
            : {},
    }
}

const renderRoute = (element: React.ReactElement, path: string, state?: unknown) => {
    const router = createMemoryRouter(
        [
            {
                path: "/tenant/:tenantId/event/:eventId/election/:electionId/*",
                element,
                action: routeAction,
            },
            {
                path: "/tenant/:tenantId/event/:eventId/election-chooser",
                element: <div>Chooser</div>,
            },
        ],
        {initialEntries: [{pathname: `${ELECTION_PATH}/${path}`, search: "?preview=true", state}]}
    )
    const view = render(
        <ThemeProvider theme={theme}>
            <RouterProvider router={router} />
        </ThemeProvider>
    )
    return {...view, router}
}

const deferCastVote = () => {
    let resolveCastVote: (result: typeof CAST_VOTE_RESULT) => void = () => undefined
    mockInsertCastVote.mockReturnValueOnce(
        new Promise((resolve) => {
            resolveCastVote = resolve
        })
    )
    return () => resolveCastVote(CAST_VOTE_RESULT)
}

beforeEach(() => {
    jest.clearAllMocks()
    mockDispatch.mockReset()
    mockInsertCastVote.mockResolvedValue(CAST_VOTE_RESULT)
    mockReauthWithGold.mockResolvedValue(undefined)
    mockIsGoldUser = false
    mockUserId = "voter-1"
    mockEmptyHashTranslation = false
    mockDisableAuth = true
    // The ballot holds the selections on the screen unless a test says otherwise.
    mockDecodeBallot.mockReset()
    mockDecodeBallot.mockImplementation(() => mockState.ballotSelections["election-1"])
    mockInterpretSelection.mockReset()
    mockInterpretSelection.mockImplementation(() => mockDecodedContests)
    mockDecodedContests = []
    mockIsKiosk = false
    mockVoterContext = {loading: false}
    mockElectionQueryData = undefined
    mockReceiveBallotState = {status: EReceiveBallotStatus.NOT_REQUIRED}
    mockVoterCredentialState = {status: EVoterCredentialStatus.NOT_REQUIRED}
    sessionStorage.clear()
    setUpState()
})

afterEach(() => sessionStorage.clear())

describe("contest external-ID CSS hooks", () => {
    it.each(["vote", "review"])(
        "preserves legacy classes and sanitizes external IDs on %s",
        (path) => {
            const contests = mockState.ballotStyles["election-1"]!.ballot_eml.contests
            const externalIds = ["1001", " A /B_2- ", undefined, null, "", " / ", "x".repeat(50)]
            mockState.ballotStyles["election-1"]!.ballot_eml.contests = externalIds.map(
                (external_id, index) => ({
                    ...contests[0],
                    id: `imported-${index}`,
                    external_id,
                    presentation: {pagination_policy: "all"},
                })
            )
            const {container} = renderRoute(
                path === "vote" ? <VotingScreen /> : <ReviewScreen />,
                path
            )
            const wrappers = container.querySelectorAll(".contest-container")
            expect(wrappers).toHaveLength(externalIds.length)
            const expected = ["c-1001", "c-AB_2-", "", "", "", "", `c-${"x".repeat(38)}`]
            wrappers.forEach((wrapper, index) => {
                expect(wrapper).toHaveClass(`contest-${index}`)
                expect(
                    Array.from(wrapper.classList).filter((name) => name.startsWith("c-"))
                ).toEqual(expected[index] ? [expected[index]] : [])
            })
        }
    )

    it("keeps external IDs across voting pages and reordered review contests", async () => {
        const contests = mockState.ballotStyles["election-1"]!.ballot_eml.contests
        Object.assign(contests[0], {external_id: "1001"})
        Object.assign(contests[1], {external_id: "1002"})
        const vote = renderRoute(<VotingScreen />, "vote")
        expect(vote.container.querySelector(".contest-0")).toHaveClass("c-1001")
        await userEvent
            .setup()
            .click(screen.getByRole("button", {name: "votingScreen.reviewButton"}))
        expect(vote.container.querySelector(".contest-0")).toHaveClass("c-1002")
        vote.unmount()
        contests.reverse()
        const review = renderRoute(<ReviewScreen />, "review")
        expect(review.container.querySelector(".contest-0")).toHaveClass("c-1002")
        expect(review.container.querySelector(".contest-1")).toHaveClass("c-1001")
    })
})

describe("selection-screen Back", () => {
    it.each(["{Enter}", " "])(
        "returns to the previous contest with %s without leaving the ballot",
        async (key) => {
            const user = userEvent.setup()
            const {router} = renderRoute(<VotingScreen />, "vote")
            await user.click(screen.getByRole("button", {name: "votingScreen.reviewButton"}))
            expect(screen.getByRole("heading", {name: "Second contest"})).toBeInTheDocument()
            const back = screen.getByRole("button", {name: "votingScreen.backButton"})
            expect(back.tagName).toBe("BUTTON")
            await user.tab()
            await user.tab()
            expect(back).toHaveFocus()
            await user.tab()
            await user.tab({shift: true})
            expect(back).toHaveFocus()
            await user.keyboard(key)
            expect(screen.getByRole("heading", {name: "First contest"})).toBeInTheDocument()
            expect(router.state.location.pathname + router.state.location.search).toBe(
                `${ELECTION_PATH}/vote?preview=true`
            )
            expect(mockDispatch).not.toHaveBeenCalledWith(clearIsVoted())
        }
    )

    it.each([
        ["start-screen", "{Enter}", `${ELECTION_PATH}/start`],
        ["start-screen", " ", `${ELECTION_PATH}/start`],
        ["election-selection-screen", "{Enter}", "/tenant/tenant-1/event/event-1/election-chooser"],
        ["election-selection-screen", " ", "/tenant/tenant-1/event/event-1/election-chooser"],
        [undefined, " ", "/tenant/tenant-1/event/event-1/election-chooser"],
    ] as const)(
        "uses back policy %s on the first contest with %s",
        async (backPolicy, key, expectedPath) => {
            setUpState({backPolicy})
            const user = userEvent.setup()
            const {router} = renderRoute(<VotingScreen />, "vote")
            await user.tab()
            await user.tab()
            await user.tab()
            expect(screen.getByRole("button", {name: "votingScreen.backButton"})).toHaveFocus()
            await user.keyboard(key)
            expect(router.state.location.pathname + router.state.location.search).toBe(
                `${expectedPath}?preview=true`
            )
            expect(mockDispatch).toHaveBeenCalledWith(clearIsVoted())
        }
    )
})

describe("Confirmation ballot locator links", () => {
    it.each([
        [true, "?kiosk"],
        [false, ""],
    ] as const)("preserves the authenticated voting mode: kiosk=%s", async (kiosk, search) => {
        setUpState({storedConfirmation: true})
        mockState.confirmationScreenData["election-1"] = {ballotId: BALLOT_ID, isDemo: false}
        mockIsKiosk = kiosk
        mockInsertCastVote.mockResolvedValue({data: {create_ballot_receipt: {id: "receipt-1"}}})
        const {router} = renderRoute(<ConfirmationScreen />, "confirmation")

        const locatorUrl = `${window.location.origin}${ELECTION_PATH}/ballot-locator/${BALLOT_ID}${search}`
        for (const link of screen.getAllByTestId("ballot-id")) {
            expect(link).toHaveAttribute("href", locatorUrl)
            if (kiosk) {
                expect(link).not.toHaveAttribute("target")
            } else {
                expect(link).toHaveAttribute("target", "_blank")
            }
        }
        await userEvent
            .setup()
            .click(screen.getByRole("button", {name: "confirmationScreen.printButton"}))
        expect(mockInsertCastVote).toHaveBeenCalledWith({
            variables: {
                ballot_id: BALLOT_ID,
                ballot_tracker_url: locatorUrl,
                election_event_id: "event-1",
                tenant_id: "tenant-1",
                election_id: "election-1",
            },
        })
        if (kiosk) {
            for (const link of screen.getAllByTestId("ballot-id")) {
                await userEvent.setup().click(link)
                expect(router.state.location.pathname + router.state.location.search).toBe(
                    `${ELECTION_PATH}/ballot-locator/${BALLOT_ID}${search}`
                )
                expect(mockLogout).not.toHaveBeenCalled()
            }
        }
    })
})

describe("Printing the vote receipt", () => {
    const PRINT = {name: "confirmationScreen.printButton"}

    const confirmationWith = (isDemo: boolean) => {
        setUpState({storedConfirmation: true})
        mockState.confirmationScreenData["election-1"] = {ballotId: BALLOT_ID, isDemo}
        return renderRoute(<ConfirmationScreen />, "confirmation")
    }

    it("keeps Print labelled and busy while the receipt is made, and takes one press", async () => {
        mockInsertCastVote.mockReturnValue(new Promise(() => undefined))
        confirmationWith(false)
        const user = userEvent.setup()

        await user.click(screen.getByRole("button", PRINT))
        const print = screen.getByRole("button", PRINT)
        expect(print).toHaveAttribute("aria-busy", "true")
        expect(print).not.toHaveClass("Mui-disabled")
        expect(print).toHaveTextContent("confirmationScreen.printButton")

        await user.click(print)
        expect(mockInsertCastVote).toHaveBeenCalledTimes(1)
    })

    it("comes back and says so when the receipt can't be made", async () => {
        mockInsertCastVote.mockRejectedValue(new Error("receipt failed"))
        const {container} = confirmationWith(false)

        await userEvent.setup().click(screen.getByRole("button", PRINT))

        await waitFor(() =>
            expect(
                container.ownerDocument.querySelector(".print-receipt-error-dialog")
            ).not.toBeNull()
        )
        const print = screen.getByRole("button", PRINT)
        expect(print).not.toHaveAttribute("aria-busy")
        expect(print).not.toBeDisabled()
    })

    it("is not left busy behind a demo vote's dialog", async () => {
        // A demo vote is known by its ballot style's demo key.
        setUpState()
        const ballotEml = mockState.ballotStyles["election-1"]!.ballot_eml
        ballotEml.public_key = {...ballotEml.public_key!, is_demo: true}
        mockState.confirmationScreenData["election-1"] = {ballotId: BALLOT_ID, isDemo: true}
        renderRoute(<ConfirmationScreen />, "confirmation")
        const user = userEvent.setup()

        await user.click(screen.getByRole("button", PRINT))
        expect(document.querySelector(".demo-print-receipt-dialog")).not.toBeNull()
        expect(screen.getByRole("button", PRINT)).not.toHaveAttribute("aria-busy")

        await user.click(
            screen.getByRole("button", {name: "confirmationScreen.demoPrintDialog.ok"})
        )
        expect(document.querySelector(".demo-print-receipt-dialog")).toBeNull()
        await user.click(screen.getByRole("button", PRINT))
        expect(document.querySelector(".demo-print-receipt-dialog")).not.toBeNull()
        expect(mockInsertCastVote).not.toHaveBeenCalled()
    })
})

describe("admin-portal preview of a publication made after key generation", () => {
    it("shows the demo confirmation: no ballot locator link and no receipt", async () => {
        // The ballot style has keys and is not marked as demo. A preview runs
        // with authentication disabled and leaves a flag in session storage.
        mockDisableAuth = true
        sessionStorage.setItem("isDemo", "true")
        expect(mockState.ballotStyles["election-1"]!.ballot_eml.public_key?.is_demo).toBe(false)
        renderRoute(<ConfirmationScreen />, "confirmation")
        const links = screen.getAllByTestId("ballot-id")
        expect(links.length).toBeGreaterThan(0)
        for (const link of links) {
            expect(link.getAttribute("href") ?? "").not.toContain("ballot-locator")
            expect(link).not.toHaveAttribute("target")
        }
        await userEvent
            .setup()
            .click(screen.getByRole("button", {name: "confirmationScreen.printButton"}))
        expect(document.querySelector(".demo-print-receipt-dialog")).not.toBeNull()
        expect(mockInsertCastVote).not.toHaveBeenCalled()
    })
})

describe("Ballot ID copy visibility", () => {
    it("can hide the complete receipt ID row without hiding verification or actions", async () => {
        setUpState({storedConfirmation: true})
        mockState.confirmationScreenData["election-1"] = {
            ballotId: BALLOT_ID,
            isDemo: true,
            auditButtonCfg: EVotingPortalAuditButtonCfg.SHOW,
        }
        const user = userEvent.setup()
        const {container} = renderRoute(<ConfirmationScreen />, "confirmation")
        const row = container.querySelector(".ballot-id-container")!
        expect(row).toContainElement(
            screen.getByRole("button", {name: "reviewScreen.copyBallotId"})
        )
        expect(row.querySelector(".ballot-id-help-button")).toHaveProperty("tagName", "BUTTON")
        expect(row.querySelector(".ballot-id-value-desktop")).toHaveTextContent(BALLOT_ID)
        expect(row.querySelector(".ballot-id-value-mobile")).toBeNull()
        expect(container.querySelector(".finish-button-label")).toHaveTextContent(
            "confirmationScreen.finishButton"
        )
        const style = document.createElement("style")
        style.textContent = ".confirmation-screen .ballot-id-container { display: none; }"
        document.head.appendChild(style)
        try {
            expect(row).not.toBeVisible()
            expect(screen.queryByRole("button", {name: "reviewScreen.copyBallotId"})).toBeNull()
            const qr = container.querySelector(".qr-code-svg")!
            expect(qr).toBeVisible()
            expect(qr).toHaveAccessibleName("confirmationScreen.verifyCastDescription")
            expect(
                screen.getByRole("button", {name: "confirmationScreen.printButton"})
            ).toBeVisible()
            expect(
                screen.getByRole("button", {name: "confirmationScreen.finishButton"})
            ).toBeVisible()
            for (let index = 0; index < 4; index++) {
                await user.tab()
                expect(row).not.toContainElement(document.activeElement as HTMLElement)
            }
        } finally {
            style.remove()
        }
    })

    it.each([
        [EVotingPortalAuditButtonCfg.SHOW, true],
        [EVotingPortalAuditButtonCfg.SHOW_IN_HELP, true],
        [EVotingPortalAuditButtonCfg.NOT_SHOW, false],
        [undefined, true],
    ] as const)(
        "preserves copy visibility for %s across gold reauthentication",
        async (auditButtonCfg, visible) => {
            setUpState({auditButtonCfg})
            const election = mockState.elections["election-1"]!
            const presentation = {
                ...election.presentation,
                consolidated_report_policy: EConsolidatedReportPolicy.DO_NOT_GENERATE,
                cast_vote_gold_level: ECastVoteGoldLevelPolicy.GOLD_LEVEL,
            }
            election.presentation = presentation
            mockDisableAuth = false
            const user = userEvent.setup()
            const review = renderRoute(<ReviewScreen />, "review")
            expect(Boolean(screen.queryByRole("button", {name: "reviewScreen.copyBallotId"}))).toBe(
                visible
            )
            await user.click(screen.getByRole("button", {name: "reviewScreen.castBallotButton"}))
            await waitFor(() => expect(mockReauthWithGold).toHaveBeenCalledTimes(1))
            expect(mockInsertCastVote).not.toHaveBeenCalled()
            expect(JSON.parse(sessionStorage.getItem(BALLOT_DATA_KEY)!)).toMatchObject({
                ballotId: BALLOT_ID,
                isDemo: false,
                auditButtonCfg: auditButtonCfg ?? EVotingPortalAuditButtonCfg.SHOW,
            })
            review.unmount()

            mockState = store.getState()
            mockIsGoldUser = true
            mockElectionQueryData = {
                sequent_backend_election: [
                    {
                        id: election.id,
                        presentation: {
                            ...presentation,
                            audit_button_cfg: EVotingPortalAuditButtonCfg.SHOW,
                        },
                        status: {voting_status: "open"},
                    },
                ],
            }
            mockDispatch.mockImplementation((action) => {
                if (setConfirmationScreenData.match(action)) {
                    mockState = {
                        ...mockState,
                        confirmationScreenData: confirmationScreenDataReducer(
                            mockState.confirmationScreenData,
                            action
                        ),
                    }
                }
            })
            const authenticatedReview = renderRoute(<ReviewScreen />, "review")
            await waitFor(() =>
                expect(mockDispatch).toHaveBeenCalledWith(
                    setConfirmationScreenData({
                        electionId: "election-1",
                        confirmationScreenData: {
                            ballotId: BALLOT_ID,
                            isDemo: false,
                            auditButtonCfg: auditButtonCfg ?? EVotingPortalAuditButtonCfg.SHOW,
                        },
                    })
                )
            )
            expect(mockInsertCastVote).toHaveBeenCalledTimes(1)
            expect(mockInsertCastVote).toHaveBeenCalledWith({
                variables: {electionId: "election-1", ballotId: BALLOT_ID, content: "{}"},
            })
            expect(sessionStorage.getItem(BALLOT_DATA_KEY)).toBeNull()
            expect(mockState.ballotStyles).toEqual({})
            expect(mockState.elections).toEqual({})
            authenticatedReview.unmount()

            renderRoute(<ConfirmationScreen />, "confirmation")
            expect(screen.getByText(BALLOT_ID)).toBeInTheDocument()
            expect(Boolean(screen.queryByRole("button", {name: "reviewScreen.copyBallotId"}))).toBe(
                visible
            )
        }
    )

    it.each([
        [EVotingPortalAuditButtonCfg.SHOW, true],
        [EVotingPortalAuditButtonCfg.SHOW_IN_HELP, true],
        [EVotingPortalAuditButtonCfg.NOT_SHOW, false],
        [undefined, true],
    ] as const)("matches Review on success for audit policy %s", (auditButtonCfg, visible) => {
        setUpState({auditButtonCfg})
        const review = renderRoute(<ReviewScreen />, "review")
        expect(Boolean(screen.queryByRole("button", {name: "reviewScreen.copyBallotId"}))).toBe(
            visible
        )
        review.unmount()
        renderRoute(<ConfirmationScreen />, "confirmation")
        expect(Boolean(screen.queryByRole("button", {name: "reviewScreen.copyBallotId"}))).toBe(
            visible
        )
        expect(screen.getByText(BALLOT_ID)).toBeInTheDocument()
        const help = within(screen.getByText(BALLOT_ID).parentElement!).getByRole("button", {
            name: "a11y.helpAbout",
        })
        const actions = help.closest(".ballot-id-actions")!
        expect(actions).not.toBeNull()
        expect(Boolean(actions.querySelector(".hash-copy-button"))).toBe(visible)
    })

    it("shows no copy control on either screen for fully acclaimed elections", () => {
        setUpState({isFullyAcclaimed: true})
        const review = renderRoute(<ReviewScreen />, "review")
        expect(screen.queryByRole("button", {name: "reviewScreen.copyBallotId"})).toBeNull()
        review.unmount()
        renderRoute(<ConfirmationScreen />, "confirmation")
        expect(screen.queryByRole("button", {name: "reviewScreen.copyBallotId"})).toBeNull()
        expect(screen.queryByText(BALLOT_ID)).toBeNull()
    })

    it.each([false, true])(
        "copies the full success-screen ID, including stored confirmation: %s",
        async (storedConfirmation) => {
            setUpState({storedConfirmation})
            const user = userEvent.setup()
            const writeText = jest.spyOn(navigator.clipboard, "writeText").mockResolvedValue()
            renderRoute(<ConfirmationScreen />, "confirmation")
            const copy = screen.getByRole("button", {name: "reviewScreen.copyBallotId"})
            expect(copy).toHaveTextContent("reviewScreen.copyBallotIdShort")
            await user.click(copy)
            expect(writeText).toHaveBeenCalledWith(BALLOT_ID)
            expect(
                screen.getByRole("button", {name: "reviewScreen.ballotIdCopied"})
            ).toHaveTextContent("reviewScreen.ballotIdCopiedShort")
        }
    )
})

describe("pending cast", () => {
    it.each([false, true])(
        "disposes only the legacy ballot that was cast, new ballot=%s",
        async (newBallot) => {
            mockDisableAuth = false
            const resolveCastVote = deferCastVote()
            renderRoute(<ReviewScreen />, "review")
            await userEvent
                .setup()
                .click(screen.getByRole("button", {name: "reviewScreen.castBallotButton"}))
            if (newBallot) {
                const current = mockState.auditableBallots["election-1"]!
                mockState = {
                    ...mockState,
                    auditableBallots: {
                        ...mockState.auditableBallots,
                        "election-1": {
                            ...current,
                            auditableBallot: {
                                ...current.auditableBallot!,
                                ballot_hash: "new-ballot-hash",
                            },
                        },
                    },
                }
            }
            mockDispatch.mockImplementation((action) => {
                mockState = {
                    ...mockState,
                    auditableBallots: auditableBallotsReducer(mockState.auditableBallots, action),
                }
            })
            resolveCastVote()
            await waitFor(() => expect(routeAction).toHaveBeenCalledTimes(1))
            expect(mockState.auditableBallots["election-1"]?.auditableBallot?.ballot_hash).toBe(
                newBallot ? "new-ballot-hash" : undefined
            )
            expect(mockForgetVoterSigningKey).toHaveBeenCalledTimes(newBallot ? 0 : 1)
            expect(mockDispatch).toHaveBeenCalledWith(
                setConfirmationScreenData({
                    electionId: "election-1",
                    confirmationScreenData: {ballotId: BALLOT_ID, isDemo: false},
                })
            )
        }
    )

    it("disables the cast button and shows progress while the cast is pending", async () => {
        mockDisableAuth = false
        const resolveCastVote = deferCastVote()
        const user = userEvent.setup()
        renderRoute(<ReviewScreen />, "review")
        const cast = screen.getByRole("button", {name: "reviewScreen.castBallotButton"})
        expect(cast).toBeEnabled()
        expect(cast.querySelector(".cast-ballot-progress")).toBeNull()
        await user.click(cast)
        expect(mockInsertCastVote).toHaveBeenCalledTimes(1)
        expect(cast).toBeDisabled()
        expect(cast.querySelector(".cast-ballot-progress")).toBeInTheDocument()
        // user-event will not click the disabled button, which has pointer-events: none.
        fireEvent.click(cast)
        resolveCastVote()
        await waitFor(() => expect(routeAction).toHaveBeenCalledTimes(1))
        expect(mockInsertCastVote).toHaveBeenCalledTimes(1)
    })

    it("hides the review actions while the gold reauthentication cast is pending", async () => {
        const election = mockState.elections["election-1"]!
        election.presentation = {
            ...election.presentation,
            consolidated_report_policy: EConsolidatedReportPolicy.DO_NOT_GENERATE,
            cast_vote_gold_level: ECastVoteGoldLevelPolicy.GOLD_LEVEL,
        }
        // The stored ballot is cast only when some ballot state is missing. Dropping
        // just the selections keeps what the page needs to render the actions.
        mockState = {...mockState, ballotSelections: {}}
        mockIsGoldUser = true
        const ballotData: SessionBallotData = {
            owner: {tenantId: "tenant-1", eventId: "event-1", userId: "voter-1"},
            ballotId: BALLOT_ID,
            electionId: "election-1",
            isDemo: false,
            ballot: "{}",
        }
        sessionStorage.setItem(BALLOT_DATA_KEY, JSON.stringify(ballotData))
        sessionStorage.setItem(BALLOT_DATA_EXPIRATION_KEY, String(Date.now() + 60_000))
        const resolveCastVote = deferCastVote()
        renderRoute(<ReviewScreen />, "review")
        expect(mockInsertCastVote).toHaveBeenCalledWith({
            variables: {electionId: "election-1", ballotId: BALLOT_ID, content: "{}"},
        })
        expect(screen.getByRole("progressbar", {name: "a11y.loading"})).toBeInTheDocument()
        expect(screen.queryByRole("button", {name: "reviewScreen.castBallotButton"})).toBeNull()
        resolveCastVote()
        await waitFor(() => expect(routeAction).toHaveBeenCalledTimes(1))
        expect(mockInsertCastVote).toHaveBeenCalledTimes(1)
    })
})

describe("ballot received by the ballot box at review", () => {
    const RECEIVED_BALLOT_ID = "FTBE-MHRX"
    const received = (): IReceiveBallotState => ({
        status: EReceiveBallotStatus.RECEIVED,
        ballotId: RECEIVED_BALLOT_ID,
    })
    const receivedBallot = {
        tenant_id: "tenant-1",
        election_event_id: "event-1",
        election_id: "election-1",
        ballot_hash: BALLOT_ID,
        voter_signing_pk: "voter-key",
        voter_ballot_signature: "voter-signature",
        received_at: "2028-05-08T03:00:00.000Z",
        key_id: "fd110d301d2f077d",
        received_signature: "ballot-box-signature",
        ballot_id: RECEIVED_BALLOT_ID,
    }
    const ballotBoxKey = {key_id: "fd110d301d2f077d", public_key: "ballot-box-key"}
    const receivedCast = {receivedBallot, ballotBoxKey, castSignature: "cast-signature"}
    // The ballot box has the ballot under review and has published its key.
    const receiveAtReview = () => {
        mockDisableAuth = false
        mockReceiveBallotState = received()
        mockState = {...mockState, receivedBallots: {"election-1": receivedBallot}}
        mockState.ballotStyles["election-1"]!.ballot_eml.ballot_box_key = ballotBoxKey
    }
    beforeEach(() => {
        mockSignReceivedCast.mockReturnValue(receivedCast)
        mockCastReceivedBallot.mockResolvedValue(true)
    })
    const requireGoldLevel = () => {
        const election = mockState.elections["election-1"]!
        election.presentation = {
            ...election.presentation,
            consolidated_report_policy: EConsolidatedReportPolicy.DO_NOT_GENERATE,
            cast_vote_gold_level: ECastVoteGoldLevelPolicy.GOLD_LEVEL,
        }
    }

    it("retains the golden signed request while pending and retries its exact signature", async () => {
        requireGoldLevel()
        receiveAtReview()
        mockState = {...mockState, ballotSelections: {}}
        mockIsGoldUser = true
        const saved: SessionBallotData = {
            owner: {tenantId: "tenant-1", eventId: "event-1", userId: "voter-1"},
            ballotId: BALLOT_ID,
            electionId: "election-1",
            isDemo: false,
            ballot: "{}",
            receivedCast,
        }
        const serialized = JSON.stringify(saved)
        const expiry = String(Date.now() + 60_000)
        sessionStorage.setItem(BALLOT_DATA_KEY, serialized)
        sessionStorage.setItem(BALLOT_DATA_EXPIRATION_KEY, expiry)
        let fail!: (value: boolean) => void
        mockCastReceivedBallot.mockImplementationOnce(
            () =>
                new Promise<boolean>((resolve) => {
                    fail = resolve
                })
        )
        renderRoute(<ReviewScreen />, "review")
        expect(mockCastReceivedBallot).toHaveBeenCalledTimes(1)
        expect(sessionStorage.getItem(BALLOT_DATA_KEY)).toBe(serialized)
        await act(async () => fail(false))
        expect(sessionStorage.getItem(BALLOT_DATA_KEY)).toBe(serialized)
        expect(routeAction).not.toHaveBeenCalled()
        await userEvent.setup().click(screen.getByRole("button", {name: "ballotPrivacy.retry"}))
        await waitFor(() => expect(routeAction).toHaveBeenCalledTimes(1))
        expect(mockCastReceivedBallot.mock.calls[1][0]).toEqual(receivedCast)
        expect(mockSignReceivedCast).not.toHaveBeenCalled()
        expect(sessionStorage.getItem(BALLOT_DATA_KEY)).toBeNull()
        expect(sessionStorage.getItem(BALLOT_DATA_EXPIRATION_KEY)).toBeNull()
    })

    it("does not confirm a ballot merely because gold login resolves", async () => {
        requireGoldLevel()
        receiveAtReview()
        renderRoute(<ReviewScreen />, "review")
        await userEvent
            .setup()
            .click(screen.getByRole("button", {name: "reviewScreen.castBallotButton"}))
        await waitFor(() => expect(mockReauthWithGold).toHaveBeenCalledTimes(1))
        expect(routeAction).not.toHaveBeenCalled()
        expect(sessionStorage.getItem(BALLOT_DATA_KEY)).not.toBeNull()
    })

    it("retries failed initial authentication without re-signing or extending expiry", async () => {
        requireGoldLevel()
        receiveAtReview()
        mockReauthWithGold.mockRejectedValue(new Error("authentication unavailable"))
        renderRoute(<ReviewScreen />, "review")
        const user = userEvent.setup()
        await user.click(screen.getByRole("button", {name: "reviewScreen.castBallotButton"}))
        await waitFor(() => expect(mockReauthWithGold).toHaveBeenCalledTimes(1))
        const saved = sessionStorage.getItem(BALLOT_DATA_KEY)
        const expiry = sessionStorage.getItem(BALLOT_DATA_EXPIRATION_KEY)
        await user.click(screen.getByRole("button", {name: "reviewScreen.castBallotButton"}))
        await waitFor(() => expect(mockReauthWithGold).toHaveBeenCalledTimes(2))
        expect(sessionStorage.getItem(BALLOT_DATA_KEY)).toBe(saved)
        expect(sessionStorage.getItem(BALLOT_DATA_EXPIRATION_KEY)).toBe(expiry)
        expect(mockSignReceivedCast).toHaveBeenCalledTimes(1)
        expect(routeAction).not.toHaveBeenCalled()
    })

    const saveRecovery = (
        overrides: Partial<SessionBallotData> = {},
        expiresAt = Date.now() + 300_000
    ) => {
        requireGoldLevel()
        receiveAtReview()
        mockState = {...mockState, ballotSelections: {}}
        const saved = {
            owner: {tenantId: "tenant-1", eventId: "event-1", userId: "voter-1"},
            ballotId: BALLOT_ID,
            electionId: "election-1",
            isDemo: false,
            ballot: "{}",
            receivedCast,
            ...overrides,
        }
        const serialized = JSON.stringify(saved)
        sessionStorage.setItem(BALLOT_DATA_KEY, serialized)
        sessionStorage.setItem(BALLOT_DATA_EXPIRATION_KEY, String(expiresAt))
        return serialized
    }

    it("renews stale gold authentication without changing the request or its expiry", async () => {
        const serialized = saveRecovery()
        const expiry = sessionStorage.getItem(BALLOT_DATA_EXPIRATION_KEY)
        mockIsGoldUser = false
        renderRoute(<ReviewScreen />, "review")
        await waitFor(() => expect(mockReauthWithGold).toHaveBeenCalledTimes(1))
        expect(mockCastReceivedBallot).not.toHaveBeenCalled()
        expect(routeAction).not.toHaveBeenCalled()
        expect(sessionStorage.getItem(BALLOT_DATA_KEY)).toBe(serialized)
        expect(sessionStorage.getItem(BALLOT_DATA_EXPIRATION_KEY)).toBe(expiry)
        mockIsGoldUser = true
        await userEvent.setup().click(screen.getByRole("button", {name: "ballotPrivacy.retry"}))
        await waitFor(() => expect(routeAction).toHaveBeenCalledTimes(1))
        expect(mockCastReceivedBallot.mock.calls[0][0]).toEqual(receivedCast)
    })

    it("keeps a recoverable request when gold authentication fails", async () => {
        const serialized = saveRecovery()
        mockReauthWithGold.mockRejectedValue(new Error("authentication unavailable"))
        renderRoute(<ReviewScreen />, "review")
        await screen.findByRole("button", {name: "ballotPrivacy.retry"})
        expect(sessionStorage.getItem(BALLOT_DATA_KEY)).toBe(serialized)
        expect(mockCastReceivedBallot).not.toHaveBeenCalled()
        expect(routeAction).not.toHaveBeenCalled()
    })

    it.each(["expired", "malformed", "wrong-owner", "wrong-election", "missing-owner"])(
        "refuses %s recovery data before casting",
        async (kind) => {
            saveRecovery(
                kind === "wrong-owner"
                    ? {owner: {tenantId: "tenant-1", eventId: "event-1", userId: "another-user"}}
                    : kind === "wrong-election"
                      ? {electionId: "other-election"}
                      : {},
                kind === "expired" ? Date.now() - 1 : Date.now() + 300_000
            )
            if (kind === "malformed") sessionStorage.setItem(BALLOT_DATA_KEY, "invalid-json")
            if (kind === "missing-owner") {
                const data = JSON.parse(sessionStorage.getItem(BALLOT_DATA_KEY)!)
                delete data.owner
                sessionStorage.setItem(BALLOT_DATA_KEY, JSON.stringify(data))
            }
            mockIsGoldUser = true
            renderRoute(<ReviewScreen />, "review")
            await screen.findByRole("button", {name: "reviewScreen.backButton"})
            expect(mockCastReceivedBallot).not.toHaveBeenCalled()
            expect(mockInsertCastVote).not.toHaveBeenCalled()
            expect(routeAction).not.toHaveBeenCalled()
            expect(sessionStorage.getItem(BALLOT_DATA_KEY)).toBeNull()
            if (kind === "expired") {
                expect(
                    screen.getByRole("link", {name: "reviewScreen.castRecovery.checkBallot"})
                ).toHaveAttribute(
                    "href",
                    `/tenant/tenant-1/event/event-1/election/election-1/ballot-locator/${RECEIVED_BALLOT_ID}?preview=true`
                )
            }
        }
    )

    it("keeps the expired receipt locator across reloads without retaining a cast request", async () => {
        saveRecovery({}, Date.now() - 1)
        mockIsGoldUser = true
        const first = renderRoute(<ReviewScreen />, "review")
        const check = await screen.findByRole("link", {
            name: "reviewScreen.castRecovery.checkBallot",
        })
        expect(check).toHaveAttribute("href", expect.stringContaining(RECEIVED_BALLOT_ID))
        expect(sessionStorage.getItem(BALLOT_DATA_KEY)).toBeNull()
        first.unmount()
        renderRoute(<ReviewScreen />, "review")
        expect(
            await screen.findByRole("link", {name: "reviewScreen.castRecovery.checkBallot"})
        ).toHaveAttribute("href", expect.stringContaining(RECEIVED_BALLOT_ID))
        expect(mockCastReceivedBallot).not.toHaveBeenCalled()
        expect(mockInsertCastVote).not.toHaveBeenCalled()
        await userEvent.setup().click(screen.getByRole("button", {name: "reviewScreen.backButton"}))
        expect(sessionStorage.getItem(BALLOT_LOCATOR_KEY)).toBeNull()
    })

    it.each(["wrong-owner", "wrong-election", "wrong-receipt"])(
        "does not retain an expired %s locator",
        async (kind) => {
            saveRecovery(
                kind === "wrong-owner"
                    ? {owner: {tenantId: "tenant-1", eventId: "event-1", userId: "other"}}
                    : kind === "wrong-election"
                      ? {electionId: "other"}
                      : {
                            receivedCast: {
                                ...receivedCast,
                                receivedBallot: {...receivedBallot, ballot_id: "invalid"},
                            },
                        },
                Date.now() - 1
            )
            mockIsGoldUser = true
            renderRoute(<ReviewScreen />, "review")
            const generic = await screen.findByRole("link", {name: "ballotLocator.locate"})
            expect(generic).toHaveAttribute("href", expect.not.stringContaining(RECEIVED_BALLOT_ID))
            expect(sessionStorage.getItem(BALLOT_LOCATOR_KEY)).toBeNull()
            expect(mockCastReceivedBallot).not.toHaveBeenCalled()
        }
    )

    it("ignores a late cast result after a different saved request replaces it", async () => {
        saveRecovery()
        mockIsGoldUser = true
        let finish!: (success: boolean) => void
        mockCastReceivedBallot.mockImplementationOnce(
            () =>
                new Promise<boolean>((resolve) => {
                    finish = resolve
                })
        )
        renderRoute(<ReviewScreen />, "review")
        const replacement = JSON.stringify({ballotId: "replacement-request"})
        sessionStorage.setItem(BALLOT_DATA_KEY, replacement)
        await act(async () => finish(true))
        expect(sessionStorage.getItem(BALLOT_DATA_KEY)).toBe(replacement)
        expect(routeAction).not.toHaveBeenCalled()
        expect(mockDispatch).not.toHaveBeenCalledWith(
            expect.objectContaining({type: setConfirmationScreenData.type})
        )
    })

    it("ends recovery when the same mounted screen changes authenticated owner", async () => {
        saveRecovery()
        mockIsGoldUser = true
        let finish!: (success: boolean) => void
        mockCastReceivedBallot.mockImplementationOnce(
            () =>
                new Promise<boolean>((resolve) => {
                    finish = resolve
                })
        )
        const view = renderRoute(<ReviewScreen />, "review")
        mockUserId = "voter-2"
        await act(async () => {
            await view.router.navigate(`${ELECTION_PATH}/review?owner=changed`)
        })
        await screen.findByRole("button", {name: "reviewScreen.backButton"})
        expect(screen.queryByRole("progressbar")).toBeNull()
        expect(sessionStorage.getItem(BALLOT_DATA_KEY)).toBeNull()
        await act(async () => finish(true))
        expect(routeAction).not.toHaveBeenCalled()
    })

    it("preserves a pending request across unmount and ignores its late result", async () => {
        const saved = saveRecovery()
        mockIsGoldUser = true
        let finish!: (success: boolean) => void
        mockCastReceivedBallot.mockImplementationOnce(
            () =>
                new Promise<boolean>((resolve) => {
                    finish = resolve
                })
        )
        const view = renderRoute(<ReviewScreen />, "review")
        view.unmount()
        await act(async () => finish(true))
        expect(sessionStorage.getItem(BALLOT_DATA_KEY)).toBe(saved)
        expect(routeAction).not.toHaveBeenCalled()
    })

    it("shows no Ballot ID and cannot cast until the ballot box has answered", () => {
        mockDisableAuth = false
        mockReceiveBallotState = {status: EReceiveBallotStatus.PENDING}
        const {container} = renderRoute(<ReviewScreen />, "review")

        expect(container.querySelector(".hash-container")).toBeNull()
        expect(screen.queryByText(BALLOT_ID)).toBeNull()
        expect(screen.queryByRole("alert")).toBeNull()
        const cast = screen.getByRole("button", {name: "reviewScreen.castBallotButton"})
        expect(cast).toBeDisabled()
        fireEvent.click(cast)
        expect(mockInsertCastVote).not.toHaveBeenCalled()
    })

    it.each([
        ["is being signed", {status: EVoterCredentialStatus.PENDING}],
        [
            "could not be signed",
            {status: EVoterCredentialStatus.FAILED, errorMsg: "reviewScreen.error.CAST_VOTE"},
        ],
    ])("cannot cast or audit a ballot that %s with a credential", (_case, credential) => {
        mockDisableAuth = false
        mockVoterCredentialState = credential
        renderRoute(<ReviewScreen />, "review")

        expect(screen.getByRole("button", {name: "reviewScreen.castBallotButton"})).toBeDisabled()
        expect(screen.getByRole("button", {name: "reviewScreen.auditButton"})).toBeDisabled()
        expect(mockReceiveBallotParams).toHaveBeenLastCalledWith(
            expect.objectContaining({awaitingSignature: true})
        )
    })

    it("casts and audits a ballot once it is signed with a credential", () => {
        mockDisableAuth = false
        mockVoterCredentialState = {status: EVoterCredentialStatus.SIGNED}
        renderRoute(<ReviewScreen />, "review")

        expect(screen.getByRole("button", {name: "reviewScreen.castBallotButton"})).toBeEnabled()
        expect(screen.getByRole("button", {name: "reviewScreen.auditButton"})).toBeEnabled()
    })

    it("shows the ballot box's Ballot ID once received and casts it by signature", async () => {
        receiveAtReview()
        const {container} = renderRoute(<ReviewScreen />, "review")

        // The mocked translation shows the first eight characters.
        expect(container.querySelector(".hash-text")).toHaveTextContent(
            `Ballot ID: ${RECEIVED_BALLOT_ID.slice(0, 8)}`
        )
        expect(container.querySelector(".hash-text")).not.toHaveTextContent(BALLOT_ID.slice(0, 8))
        const cast = screen.getByRole("button", {name: "reviewScreen.castBallotButton"})
        expect(cast).toBeEnabled()
        await userEvent.setup().click(cast)
        await waitFor(() => expect(routeAction).toHaveBeenCalledTimes(1))
        expect(mockSignReceivedCast).toHaveBeenCalledWith(receivedBallot, ballotBoxKey)
        expect(mockCastReceivedBallot).toHaveBeenCalledWith(receivedCast, expect.any(Function))
        // The ballot is not sent again: the ballot box casts the one it has.
        expect(mockInsertCastVote).not.toHaveBeenCalled()
    })

    it("stays on the review screen when the ballot box's cast receipt is not accepted", async () => {
        receiveAtReview()
        mockCastReceivedBallot.mockResolvedValue(false)
        renderRoute(<ReviewScreen />, "review")

        const cast = screen.getByRole("button", {name: "reviewScreen.castBallotButton"})
        await userEvent.setup().click(cast)

        await waitFor(() => expect(cast).toBeEnabled())
        expect(mockCastReceivedBallot).toHaveBeenCalledTimes(1)
        expect(mockInsertCastVote).not.toHaveBeenCalled()
    })

    it("returns to the ballot when the key that signed it is no longer in the page", async () => {
        receiveAtReview()
        mockSignReceivedCast.mockImplementation(() => {
            throw new Error("The key that signed the ballot is no longer in memory")
        })
        jest.spyOn(console, "error").mockImplementation(() => undefined)
        const {router} = renderRoute(<ReviewScreen />, "review")

        await userEvent
            .setup()
            .click(screen.getByRole("button", {name: "reviewScreen.castBallotButton"}))

        await waitFor(() => expect(router.state.location.pathname).toBe(`${ELECTION_PATH}/vote`))
        expect(mockCastReceivedBallot).not.toHaveBeenCalled()
        expect(mockInsertCastVote).not.toHaveBeenCalled()
        expect(routeAction).not.toHaveBeenCalled()
    })

    it("casts the ballot itself when a received ballot is of another review", async () => {
        receiveAtReview()
        mockState = {
            ...mockState,
            receivedBallots: {"election-1": {...receivedBallot, ballot_id: "0000-0000"}},
        }
        renderRoute(<ReviewScreen />, "review")

        await userEvent
            .setup()
            .click(screen.getByRole("button", {name: "reviewScreen.castBallotButton"}))

        await waitFor(() => expect(mockInsertCastVote).toHaveBeenCalledTimes(1))
        expect(mockSignReceivedCast).not.toHaveBeenCalled()
        expect(mockCastReceivedBallot).not.toHaveBeenCalled()
    })

    it("shows the error and cannot cast a ballot the ballot box did not receive", () => {
        mockDisableAuth = false
        mockReceiveBallotState = {
            status: EReceiveBallotStatus.FAILED,
            errorMsg: "reviewScreen.error.NETWORK_ERROR",
        }
        const {container} = renderRoute(<ReviewScreen />, "review")

        expect(screen.getByRole("alert")).toHaveTextContent("reviewScreen.error.NETWORK_ERROR")
        expect(container.querySelector(".hash-container")).toBeNull()
        const cast = screen.getByRole("button", {name: "reviewScreen.castBallotButton"})
        expect(cast).toBeDisabled()
        fireEvent.click(cast)
        expect(mockInsertCastVote).not.toHaveBeenCalled()
        expect(screen.getByRole("link", {name: "reviewScreen.backButton"})).toHaveAttribute(
            "href",
            `${ELECTION_PATH}/vote?preview=true`
        )
    })

    it.each([
        ["a demo ballot", true, false, false],
        ["a portal without authentication", false, true, false],
        ["an election decided by acclamation", false, false, true],
    ])("sends nothing to the ballot box for %s", (_, isDemo, disableAuth, isFullyAcclaimed) => {
        setUpState({isFullyAcclaimed})
        mockDisableAuth = disableAuth
        mockState.ballotStyles["election-1"]!.ballot_eml.public_key = {
            public_key: "key",
            is_demo: isDemo,
        }
        renderRoute(<ReviewScreen />, "review")

        expect(mockReceiveBallotParams).toHaveBeenLastCalledWith(
            expect.objectContaining({skip: true})
        )
    })

    it("sends a real ballot with the hash this device computed", () => {
        mockDisableAuth = false
        mockState.ballotStyles["election-1"]!.ballot_eml.public_key = {
            public_key: "key",
            is_demo: false,
        }
        renderRoute(<ReviewScreen />, "review")

        expect(mockReceiveBallotParams).toHaveBeenLastCalledWith({
            ballotStyle: mockState.ballotStyles["election-1"],
            auditableBallot: mockState.auditableBallots["election-1"]!.auditableBallot,
            ballotHash: BALLOT_ID,
            isMultiContest: false,
            skip: false,
            awaitingSignature: false,
        })
    })

    it("does not send a ballot whose hash is inconsistent", () => {
        mockDisableAuth = false
        mockState.auditableBallots["election-1"]!.auditableBallot!.ballot_hash = "f".repeat(64)
        renderRoute(<ReviewScreen />, "review")

        expect(mockReceiveBallotParams).toHaveBeenLastCalledWith(
            expect.objectContaining({skip: true})
        )
    })

    it("signs the cast before the gold reauthentication and casts with it after", async () => {
        requireGoldLevel()
        receiveAtReview()
        const review = renderRoute(<ReviewScreen />, "review")
        await userEvent
            .setup()
            .click(screen.getByRole("button", {name: "reviewScreen.castBallotButton"}))
        await waitFor(() => expect(mockReauthWithGold).toHaveBeenCalledTimes(1))
        expect(JSON.parse(sessionStorage.getItem(BALLOT_DATA_KEY)!)).toMatchObject({
            ballotId: BALLOT_ID,
            receivedCast,
        })
        expect(mockCastReceivedBallot).not.toHaveBeenCalled()
        review.unmount()

        mockState = store.getState()
        mockIsGoldUser = true
        mockElectionQueryData = {
            sequent_backend_election: [
                {
                    id: "election-1",
                    presentation: {
                        consolidated_report_policy: EConsolidatedReportPolicy.DO_NOT_GENERATE,
                        cast_vote_gold_level: ECastVoteGoldLevelPolicy.GOLD_LEVEL,
                    },
                    status: {voting_status: "open"},
                },
            ],
        }
        renderRoute(<ReviewScreen />, "review")

        await waitFor(() =>
            expect(mockDispatch).toHaveBeenCalledWith(
                setConfirmationScreenData({
                    electionId: "election-1",
                    confirmationScreenData: {
                        ballotId: RECEIVED_BALLOT_ID,
                        isDemo: false,
                        auditButtonCfg: EVotingPortalAuditButtonCfg.SHOW,
                    },
                })
            )
        )
        // Only the signature crossed the reload: the page signs nothing again.
        expect(mockSignReceivedCast).toHaveBeenCalledTimes(1)
        expect(mockCastReceivedBallot).toHaveBeenCalledWith(
            receivedCast,
            expect.any(Function),
            expect.any(Function)
        )
        expect(mockInsertCastVote).not.toHaveBeenCalled()
    })

    it("confirms the cast with the ballot box's Ballot ID and locates the ballot by it", () => {
        mockState = {...mockState, receivedBallots: {"election-1": receivedBallot}}
        renderRoute(<ConfirmationScreen />, "confirmation")

        expect(screen.getByText(RECEIVED_BALLOT_ID)).toBeInTheDocument()
        expect(screen.queryByText(BALLOT_ID)).toBeNull()
        for (const link of screen.getAllByTestId("ballot-id")) {
            expect(link).toHaveAttribute(
                "href",
                `${window.location.origin}${ELECTION_PATH}/ballot-locator/${RECEIVED_BALLOT_ID}`
            )
        }
    })

    it("confirms with the ballot's hash when the receipt is of another ballot", () => {
        mockState = {
            ...mockState,
            receivedBallots: {"election-1": {...receivedBallot, ballot_hash: "earlier-ballot"}},
        }
        renderRoute(<ConfirmationScreen />, "confirmation")

        expect(screen.getByText(BALLOT_ID)).toBeInTheDocument()
        expect(screen.queryByText(RECEIVED_BALLOT_ID)).toBeNull()
    })
})

describe("unfilled positions", () => {
    const CAST = "reviewScreen.castBallotButton"
    const DIALOG = "reviewScreen.unfilledContestsDialog"

    const underVote = (contestId: string): IDecodedVoteContest =>
        ({
            contest_id: contestId,
            is_explicit_invalid: false,
            choices: [],
            invalid_errors: [],
            invalid_alerts: [
                {
                    error_type: "Implicit",
                    message: "errors.implicit.underVote",
                    message_map: {numSelected: "0", max: "1"},
                },
            ],
        }) as unknown as IDecodedVoteContest

    const setUpUnderVote = (policy: EUnderVotePolicy) => {
        const contest = mockState.ballotStyles["election-1"]!.ballot_eml.contests[0]
        contest.presentation = {...contest.presentation, under_vote_policy: policy}
        mockDecodedContests = [underVote("contest-0")]
        mockDisableAuth = false
    }

    it("asks before casting, and casts only when the voter continues", async () => {
        setUpUnderVote(EUnderVotePolicy.WARN_AND_CONFIRM_IN_REVIEW)
        const user = userEvent.setup()
        renderRoute(<ReviewScreen />, "review")

        await user.click(screen.getByRole("button", {name: CAST}))
        expect(screen.getByTestId("open-dialog")).toHaveClass("unfilled-contests-dialog")
        await user.click(screen.getByRole("button", {name: `${DIALOG}.cancel`}))
        expect(screen.queryByTestId("open-dialog")).toBeNull()
        expect(mockInsertCastVote).not.toHaveBeenCalled()
        expect(screen.getByRole("heading", {name: "First contest"})).toBeVisible()

        await user.click(screen.getByRole("button", {name: CAST}))
        await user.click(screen.getByRole("button", {name: `${DIALOG}.ok`}))
        await waitFor(() => expect(routeAction).toHaveBeenCalledTimes(1))
        expect(mockInsertCastVote).toHaveBeenCalledTimes(1)
    })

    it("takes the place of the election's cast confirmation", async () => {
        setUpUnderVote(EUnderVotePolicy.WARN_AND_CONFIRM_IN_REVIEW)
        mockState.ballotStyles["election-1"]!.ballot_eml.election_presentation!.cast_vote_confirm =
            true
        const user = userEvent.setup()
        renderRoute(<ReviewScreen />, "review")

        await user.click(screen.getByRole("button", {name: CAST}))
        expect(screen.getByTestId("open-dialog")).toHaveClass("unfilled-contests-dialog")
        await user.click(screen.getByRole("button", {name: `${DIALOG}.ok`}))
        await waitFor(() => expect(mockInsertCastVote).toHaveBeenCalledTimes(1))
        expect(screen.queryByTestId("open-dialog")).toBeNull()
    })

    it("leaves the election's cast confirmation alone when every position is filled", async () => {
        setUpUnderVote(EUnderVotePolicy.WARN_AND_CONFIRM_IN_REVIEW)
        mockDecodedContests = []
        mockState.ballotStyles["election-1"]!.ballot_eml.election_presentation!.cast_vote_confirm =
            true
        const user = userEvent.setup()
        renderRoute(<ReviewScreen />, "review")

        await user.click(screen.getByRole("button", {name: CAST}))
        expect(screen.getByTestId("open-dialog")).toHaveClass("confirm-cast-ballot-dialog")
    })

    it.each([EUnderVotePolicy.WARN_ONLY_IN_REVIEW, EUnderVotePolicy.WARN_AND_ALERT])(
        "does not ask under the %s policy",
        async (policy) => {
            setUpUnderVote(policy)
            const user = userEvent.setup()
            renderRoute(<ReviewScreen />, "review")

            await user.click(screen.getByRole("button", {name: CAST}))
            await waitFor(() => expect(mockInsertCastVote).toHaveBeenCalledTimes(1))
            expect(screen.queryByTestId("open-dialog")).toBeNull()
        }
    )

    it("does not ask a voter who declined to vote", async () => {
        setUpUnderVote(EUnderVotePolicy.WARN_AND_CONFIRM_IN_REVIEW)
        mockState = {
            ...mockState,
            extra: {...mockState.extra, declinedToVote: {"election-1": true}},
        }
        const user = userEvent.setup()
        renderRoute(<ReviewScreen />, "review")

        await user.click(screen.getByRole("button", {name: CAST}))
        await waitFor(() => expect(mockInsertCastVote).toHaveBeenCalledTimes(1))
        expect(screen.queryByTestId("open-dialog")).toBeNull()
    })
})

describe("Apollo 4 cast failures", () => {
    it.each([
        [
            new CombinedGraphQLErrors({
                errors: [{message: "Cannot cast", extensions: {code: "AreaNotFound"}}],
            }),
            "CAST_VOTE_AreaNotFound",
        ],
        [
            new CombinedGraphQLErrors({
                errors: [{message: "Cannot cast", extensions: {code: "CheckStatusFailed"}}],
            }),
            "CAST_VOTE_CheckStatusFailed",
        ],
        [
            new CombinedGraphQLErrors({
                errors: [
                    {
                        message: "Cannot cast",
                        extensions: {code: "InsertFailedExceedsAllowedRevotes"},
                    },
                ],
            }),
            "CAST_VOTE_InsertFailedExceedsAllowedRevotes",
        ],
        [new TypeError("Failed to fetch"), "NETWORK_ERROR"],
    ])("shows the specific failure and permits a successful retry: %s", async (error, message) => {
        mockDisableAuth = false
        mockInsertCastVote.mockRejectedValueOnce(error)
        const user = userEvent.setup()
        renderRoute(<ReviewScreen />, "review")
        const cast = screen.getByRole("button", {name: "reviewScreen.castBallotButton"})
        await user.click(cast)
        expect(await screen.findByRole("alert")).toHaveTextContent(`reviewScreen.error.${message}`)
        expect(cast).toBeEnabled()
        expect(mockInsertCastVote).toHaveBeenCalledTimes(1)
        await user.click(cast)
        await waitFor(() => expect(mockInsertCastVote).toHaveBeenCalledTimes(2))
        expect(mockInsertCastVote).toHaveBeenCalledTimes(2)
        expect(mockInsertCastVote.mock.calls[1]).toEqual(mockInsertCastVote.mock.calls[0])
    })
})

describe("review ballot hash integrity", () => {
    it("renders the hash-integrity error instead of crashing when only the recorded hash differs", () => {
        const validReview = renderRoute(<ReviewScreen />, "review")
        expect(screen.queryByRole("alert")).toBeNull()
        expect(screen.getByRole("heading", {name: "First contest"})).toBeVisible()
        validReview.unmount()

        mockState.auditableBallots["election-1"]!.auditableBallot!.ballot_hash = "f".repeat(64)
        renderRoute(<ReviewScreen />, "review")
        expect(screen.getByRole("alert")).toHaveTextContent("reviewScreen.error.INCONSISTENT_HASH")
        expect(screen.queryByText("errors.encoding.writeInCharsExceeded")).toBeNull()
        expect(screen.getByRole("heading", {name: "First contest"})).toBeVisible()
        expect(mockInsertCastVote).not.toHaveBeenCalled()
    })
})

it.each([false, true])(
    "blocks a mismatched ballot before casting or gold reauthentication: gold=%s",
    async (gold) => {
        mockDisableAuth = false
        if (gold)
            mockState.elections["election-1"]!.presentation!.cast_vote_gold_level =
                ECastVoteGoldLevelPolicy.GOLD_LEVEL
        const user = userEvent.setup()
        const valid = renderRoute(<ReviewScreen />, "review")
        await user.click(screen.getByRole("button", {name: "reviewScreen.castBallotButton"}))
        await waitFor(() =>
            expect(gold ? mockReauthWithGold : mockInsertCastVote).toHaveBeenCalledTimes(1)
        )
        valid.unmount()
        jest.clearAllMocks()
        sessionStorage.clear()
        mockState.auditableBallots["election-1"]!.auditableBallot!.ballot_hash = "f".repeat(64)
        const invalid = renderRoute(<ReviewScreen />, "review")
        const cast = screen.getByRole("button", {name: "reviewScreen.castBallotButton"})
        fireEvent.click(cast)
        expect(mockInsertCastVote).not.toHaveBeenCalled()
        expect(mockReauthWithGold).not.toHaveBeenCalled()
        expect(sessionStorage.getItem(BALLOT_DATA_KEY)).toBeNull()
        expect(cast).toBeDisabled()
        await user.click(screen.getByRole("link", {name: "reviewScreen.backButton"}))
        expect(invalid.router.state.location.pathname).toBe(`${ELECTION_PATH}/vote`)
    }
)

it("keeps the integrity guard active with an empty custom error translation", () => {
    mockEmptyHashTranslation = true
    mockDisableAuth = false
    mockState.auditableBallots["election-1"]!.auditableBallot!.ballot_hash = "f".repeat(64)
    renderRoute(<ReviewScreen />, "review")
    const cast = screen.getByRole("button", {name: "reviewScreen.castBallotButton"})
    fireEvent.click(cast)
    expect(cast).toBeDisabled()
    expect(mockInsertCastVote).not.toHaveBeenCalled()
    expect(mockReauthWithGold).not.toHaveBeenCalled()
})

it.each([
    [false, false],
    [true, false],
    [false, true],
    [true, true],
])(
    "blocks an inconsistent automatic gold cast: demo=%s, empty translation=%s",
    async (isDemo, emptyTranslation) => {
        mockDisableAuth = false
        mockIsGoldUser = true
        mockState.elections["election-1"]!.presentation!.cast_vote_gold_level =
            ECastVoteGoldLevelPolicy.GOLD_LEVEL
        // Match the supported partial-state reauthentication path: the ballot
        // is still available for integrity checking, but selections are absent.
        mockState = {...mockState, ballotSelections: {}}
        const storeBallot = () => {
            const ballotData: SessionBallotData = {
                owner: {tenantId: "tenant-1", eventId: "event-1", userId: "voter-1"},
                ballotId: BALLOT_ID,
                electionId: "election-1",
                isDemo,
                ballot: "{}",
            }
            sessionStorage.setItem(BALLOT_DATA_KEY, JSON.stringify(ballotData))
            sessionStorage.setItem(BALLOT_DATA_EXPIRATION_KEY, String(Date.now() + 60_000))
        }
        storeBallot()
        const valid = renderRoute(<ReviewScreen />, "review")
        await waitFor(() => expect(routeAction).toHaveBeenCalledTimes(1))
        expect(mockInsertCastVote).toHaveBeenCalledTimes(isDemo ? 0 : 1)
        expect(mockDispatch).toHaveBeenCalledWith(
            expect.objectContaining({type: "castVotes/addCastVotes"})
        )
        valid.unmount()
        jest.clearAllMocks()

        storeBallot()
        mockEmptyHashTranslation = emptyTranslation
        mockState.auditableBallots["election-1"]!.auditableBallot!.ballot_hash = "f".repeat(64)
        const invalid = renderRoute(<ReviewScreen />, "review")
        expect(mockInsertCastVote).not.toHaveBeenCalled()
        expect(mockDispatch).not.toHaveBeenCalledWith(
            expect.objectContaining({type: "castVotes/addCastVotes"})
        )
        expect(routeAction).not.toHaveBeenCalled()
        expect(mockReauthWithGold).not.toHaveBeenCalled()
        expect(screen.getByRole("button", {name: "reviewScreen.castBallotButton"})).toBeDisabled()
        if (!emptyTranslation)
            expect(screen.getByRole("alert")).toHaveTextContent(
                "reviewScreen.error.INCONSISTENT_HASH"
            )
        await userEvent.setup().click(screen.getByRole("link", {name: "reviewScreen.backButton"}))
        expect(invalid.router.state.location.pathname).toBe(`${ELECTION_PATH}/vote`)
    }
)

describe("the demo ballot ID", () => {
    it("opens its explanation from the keyboard", async () => {
        // A demo has no tracker to link to, so the identifier explains that when
        // activated. As an anchor without `href` it was out of the tab order and
        // only a mouse could open the dialog.
        setUpState({storedConfirmation: true})
        mockState.confirmationScreenData["election-1"] = {
            ballotId: BALLOT_ID,
            isDemo: true,
            auditButtonCfg: EVotingPortalAuditButtonCfg.SHOW,
        }
        const user = userEvent.setup()
        const {container} = renderRoute(<ConfirmationScreen />, "confirmation")

        const wide = container.querySelector<HTMLElement>(".ballot-id-value-desktop")!
        expect(wide.tagName).toBe("BUTTON")
        expect(wide).not.toHaveAttribute("href")
        wide.focus()
        await user.keyboard("{Enter}")

        expect(await screen.findByTestId("open-dialog")).toHaveClass("demo-ballot-url-dialog")
    })
})

describe("slate ballot tabs", () => {
    const configureSlate = () => {
        const ballotEml = mockState.ballotStyles["election-1"]!.ballot_eml
        const [first] = ballotEml.contests
        const member = first.candidates[0]
        ballotEml.election_annotations = {
            "sequent.slates": JSON.stringify({
                version: 1,
                mobile_candidate_lists: "expanded",
                slates: [
                    {id: "forward", name: {en: "Forward"}, members: {[first.id]: [member.id]}},
                ],
            }),
        }
        return {contest: first, member}
    }

    const selectedTab = () =>
        screen.getAllByRole("tab").find((tab) => tab.getAttribute("aria-selected") === "true")
            ?.textContent

    it("shows the ordinary ballot, without tabs, when the election has no slates", () => {
        renderRoute(<VotingScreen />, "vote")

        expect(screen.queryByRole("tablist")).toBeNull()
        expect(screen.getByRole("heading", {level: 2})).toBeVisible()
    })

    it("opens on the slates and keeps the contests mounted behind the other tab", () => {
        const {contest} = configureSlate()
        const {container} = renderRoute(<VotingScreen />, "vote")

        expect(selectedTab()).toBe("slates.tabs.slates")
        expect(screen.getByRole("heading", {level: 3, name: "Forward"})).toBeVisible()
        expect(container.querySelector(".contest-container")).toHaveTextContent(contest.name ?? "")
        expect(container.querySelector(".slate-ballot-panel-candidates")).toHaveAttribute("hidden")
    })

    it("shows the contests when the voter picks the individual candidates", async () => {
        configureSlate()
        const {container} = renderRoute(<VotingScreen />, "vote")

        await userEvent.setup().click(screen.getByRole("tab", {name: "slates.tabs.candidates"}))

        expect(selectedTab()).toBe("slates.tabs.candidates")
        expect(container.querySelector(".slate-ballot-panel-candidates")).not.toHaveAttribute(
            "hidden"
        )
        expect(container.querySelector(".slate-ballot-panel-slates")).toHaveAttribute("hidden")
    })

    it("goes through the contest pages when Next is pressed on the slates", async () => {
        configureSlate()
        const {router} = renderRoute(<VotingScreen />, "vote")

        await userEvent
            .setup()
            .click(screen.getByRole("button", {name: "votingScreen.reviewButton"}))

        expect(selectedTab()).toBe("slates.tabs.candidates")
        expect(router.state.location.pathname).toBe(`${ELECTION_PATH}/vote`)
    })

    it("marks a member selected individually and opens the candidates from Edit selections", async () => {
        const {contest, member} = configureSlate()
        mockState.ballotSelections = {
            "election-1": [
                {
                    contest_id: contest.id,
                    is_explicit_invalid: false,
                    is_decline_to_vote: false,
                    is_blank_ballot: false,
                    invalid_errors: [],
                    invalid_alerts: [],
                    choices: contest.candidates.map((candidate) => ({
                        id: candidate.id,
                        selected: candidate.id === member.id ? 0 : -1,
                    })),
                },
            ],
        }
        const {container} = renderRoute(<VotingScreen />, "vote")

        expect(container.querySelector(".slate-member-selected")).toHaveAttribute(
            "data-candidate-id",
            member.id
        )
        expect(screen.getByText("slates.selection.all")).toBeVisible()

        await userEvent.setup().click(screen.getByRole("button", {name: "slates.selection.edit"}))

        expect(selectedTab()).toBe("slates.tabs.candidates")
    })
})

describe("reviewing a ballot with slates", () => {
    const marksOf = (contest: IContest, selectedIds: string[]) => ({
        contest_id: contest.id,
        is_explicit_invalid: false,
        is_decline_to_vote: false,
        is_blank_ballot: false,
        invalid_errors: [],
        invalid_alerts: [],
        choices: contest.candidates.map((candidate) => ({
            id: candidate.id,
            selected: selectedIds.includes(candidate.id) ? 0 : -1,
        })),
    })

    const configure = (selectedIds: (contests: IContest[]) => string[][]) => {
        const ballotEml = mockState.ballotStyles["election-1"]!.ballot_eml
        const [first, second] = ballotEml.contests
        ballotEml.election_annotations = {
            "sequent.slates": JSON.stringify({
                version: 1,
                mobile_candidate_lists: "expanded",
                slates: [
                    {
                        id: "forward",
                        name: {en: "Forward"},
                        members: {
                            [first.id]: [first.candidates[0].id],
                            [second.id]: [second.candidates[0].id],
                        },
                    },
                ],
            }),
        }
        const [firstIds, secondIds] = selectedIds(ballotEml.contests)
        mockState.ballotSelections = {
            "election-1": [marksOf(first, firstIds), marksOf(second, secondIds)],
        }
        return {first, second}
    }

    const wholeSlate = (contests: IContest[]) =>
        contests.map((contest) => [contest.candidates[0].id])

    it("keeps the ordinary review screen when the election has no slates", () => {
        const {container} = renderRoute(<ReviewScreen />, "review")

        expect(container.querySelector(".review-selection-summary")).toBeNull()
        expect(container.querySelector(".review-contest-footer")).toBeNull()
    })

    it("summarizes the selections and counts every contest", () => {
        configure(wholeSlate)
        const {container} = renderRoute(<ReviewScreen />, "review")

        expect(screen.getByRole("region", {name: "slates.review.title"})).toBeVisible()
        expect(container.querySelector(".review-selection-slate-all")).toBeVisible()
        expect(container.querySelectorAll(".review-contest-count")).toHaveLength(2)
        expect(container.querySelector(".review-selection-independent")).toBeNull()
    })

    it("reports a slate changed by hand as mixed, not as the slate that was chosen", () => {
        configure(([first, second]) => [[first.candidates[1].id], [second.candidates[0].id]])
        const {container} = renderRoute(<ReviewScreen />, "review")

        expect(container.querySelector(".review-selection-slate-all")).toBeNull()
        expect(container.querySelector(".review-selection-slate-mixed")).toBeVisible()
        expect(container.querySelector(".review-selection-independent")).toBeVisible()
    })

    it("lists no slate for a blank ballot, and still counts every contest", () => {
        configure(() => [[], []])
        const {container} = renderRoute(<ReviewScreen />, "review")

        expect(screen.getByRole("region", {name: "slates.review.title"})).toBeVisible()
        expect(container.querySelector(".review-selection-lines")).toBeNull()
        expect(container.querySelectorAll(".review-contest-count")).toHaveLength(2)
    })

    it("says nothing about selections on a declined ballot", () => {
        configure(wholeSlate)
        mockState.extra = {...mockState.extra, declinedToVote: {"election-1": true}}
        const {container} = renderRoute(<ReviewScreen />, "review")

        expect(container.querySelector(".review-selection-summary")).toBeNull()
        expect(container.querySelector(".review-contest-footer")).toBeNull()
    })

    it("goes back to edit one contest, keeping the query and naming the contest", async () => {
        const {second} = configure(wholeSlate)
        const {router} = renderRoute(<ReviewScreen />, "review")

        const editLinks = screen.getAllByRole("link", {name: "slates.review.editLabel"})
        expect(editLinks).toHaveLength(2)
        await userEvent.setup().click(editLinks[1])

        expect(router.state.location.pathname).toBe(`${ELECTION_PATH}/vote`)
        expect(router.state.location.search).toBe("?preview=true")
        expect(router.state.location.state).toEqual({editContestId: second.id})
        expect(mockDispatch).not.toHaveBeenCalled()
    })

    it("opens the individual candidates on the page of the contest to edit", async () => {
        const {first, second} = configure(wholeSlate)
        renderRoute(<VotingScreen />, "vote", {editContestId: second.id})

        const heading = await screen.findByRole("heading", {level: 2, name: second.name ?? ""})
        expect(
            screen.getAllByRole("tab").find((tab) => tab.getAttribute("aria-selected") === "true")
        ).toHaveTextContent("slates.tabs.candidates")
        expect(screen.queryByRole("heading", {level: 2, name: first.name ?? ""})).toBeNull()
        await waitFor(() => expect(heading).toHaveFocus())
    })

    it("opens the page of the contest to edit in an election without slates", async () => {
        const [, second] = mockState.ballotStyles["election-1"]!.ballot_eml.contests
        renderRoute(<VotingScreen />, "vote", {editContestId: second.id})

        const heading = await screen.findByRole("heading", {level: 2, name: second.name ?? ""})
        await waitFor(() => expect(heading).toHaveFocus())
    })

    it("starts on the first page when the contest to edit is not on the ballot", () => {
        const {first} = configure(wholeSlate)
        renderRoute(<VotingScreen />, "vote", {editContestId: "unknown"})

        expect(screen.getByRole("heading", {level: 2, name: first.name ?? ""})).toBeVisible()
    })
})

describe("a ballot encrypted before the selections changed", () => {
    const selectionOf = (selectedIndex: number): BallotSelection =>
        mockState.ballotStyles["election-1"]!.ballot_eml.contests.map((contest) => ({
            contest_id: contest.id,
            is_explicit_invalid: false,
            is_decline_to_vote: false,
            is_blank_ballot: false,
            invalid_errors: [],
            invalid_alerts: [],
            choices: contest.candidates.map((candidate, index) => ({
                id: candidate.id,
                selected: index === selectedIndex ? 0 : -1,
            })),
        }))

    it("is reviewed when it holds the current selections", () => {
        mockState.ballotSelections = {"election-1": selectionOf(0)}
        mockDecodeBallot.mockReturnValue(selectionOf(0))
        const {router} = renderRoute(<ReviewScreen />, "review")

        expect(router.state.location.pathname).toBe(`${ELECTION_PATH}/review`)
        expect(screen.getByRole("button", {name: "reviewScreen.castBallotButton"})).toBeEnabled()
    })

    it("is not offered for casting: the voter continues from the voting screen", async () => {
        mockState.ballotSelections = {"election-1": selectionOf(1)}
        mockDecodeBallot.mockReturnValue(selectionOf(0))
        const {router} = renderRoute(<ReviewScreen />, "review")

        await waitFor(() => expect(router.state.location.pathname).toBe(`${ELECTION_PATH}/vote`))
        expect(router.state.location.search).toBe("?preview=true")
        expect(screen.queryByRole("button", {name: "reviewScreen.castBallotButton"})).toBeNull()
        expect(mockInsertCastVote).not.toHaveBeenCalled()
    })

    it.each([
        [
            "decoding fails",
            () =>
                mockDecodeBallot.mockImplementation(() => {
                    throw new Error("The ballot can't be decoded")
                }),
        ],
        ["decoding returns nothing", () => mockDecodeBallot.mockReturnValue(null)],
    ])("is not offered for casting when %s", async (_, setUpDecoding) => {
        mockState.ballotSelections = {"election-1": selectionOf(0)}
        setUpDecoding()
        const {router} = renderRoute(<ReviewScreen />, "review")

        await waitFor(() => expect(router.state.location.pathname).toBe(`${ELECTION_PATH}/vote`))
        expect(screen.queryByRole("button", {name: "reviewScreen.castBallotButton"})).toBeNull()
    })
})

it("exposes the three instruction steps as a named ordered list", () => {
    renderRoute(<StartScreen />, "start")
    const instructions = screen.getByRole("list", {name: "startScreen.instructionsTitle"})
    expect(instructions.tagName).toBe("OL")
    const steps = within(instructions).getAllByRole("listitem")
    expect(steps).toHaveLength(3)
    steps.forEach((step, index) => {
        expect(within(step).getByRole("heading", {level: 3})).toHaveTextContent(
            `startScreen.step${index + 1}Title`
        )
    })
})

it("keeps the audit download named when its mobile label is hidden", () => {
    setUpState({})
    renderRoute(<AuditScreen />, "audit")
    const label = screen.getByText("auditScreen.downloadButton")
    label.style.display = "none"
    expect(screen.getByRole("button", {name: "auditScreen.downloadButton"})).toBeEnabled()
})

it("browser Back from an audited ballot goes to a fresh voting screen without offering its cast", async () => {
    setUpState({})
    mockState.auditableBallots["election-1"]!.auditStatus = EBallotAuditStatus.AUDITED
    const {router} = renderRoute(<ReviewScreen />, "review")
    await waitFor(() => expect(router.state.location.pathname).toBe(`${ELECTION_PATH}/vote`))
    expect(screen.queryByRole("button", {name: "reviewScreen.castBallotButton"})).toBeNull()
    expect(mockInsertCastVote).not.toHaveBeenCalled()
})

it("returns to the start screen after auditing a declined ballot", async () => {
    mockState.auditableBallots["election-1"]!.auditStatus = EBallotAuditStatus.AUDITED
    mockState.extra = {...mockState.extra, declinedToVote: {"election-1": true}}
    const {router} = renderRoute(<ReviewScreen />, "review")

    await waitFor(() => expect(router.state.location.pathname).toBe(`${ELECTION_PATH}/start`))
    expect(router.state.location.search).toBe("?preview=true")
})

describe("browser Back after casting", () => {
    beforeEach(() => {
        mockState.confirmationScreenData = {"election-1": {ballotId: BALLOT_ID, isDemo: false}}
    })

    it.each([
        ["without", ECastVoteGoldLevelPolicy.NO_GOLD_LEVEL],
        ["with", ECastVoteGoldLevelPolicy.GOLD_LEVEL],
    ])("returns to the confirmation %s gold authentication", async (_, goldLevel) => {
        mockDisableAuth = false
        mockIsGoldUser = true
        const election = mockState.elections["election-1"]!
        election.presentation = {...election.presentation!, cast_vote_gold_level: goldLevel}
        mockState.auditableBallots = {"election-1": {isBlankBallot: false}}
        const {router} = renderRoute(<ReviewScreen />, "review")

        await waitFor(() =>
            expect(router.state.location.pathname).toBe(`${ELECTION_PATH}/confirmation`)
        )
        expect(router.state.location.search).toBe("?preview=true")
        // Reading the selections needs the encryption policy of the cast ballot.
        expect(mockInterpretSelection).not.toHaveBeenCalled()
        expect(screen.queryByRole("alert")).toBeNull()
        expect(mockInsertCastVote).not.toHaveBeenCalled()
    })

    it("does not take a ballot audited later for the cast one", async () => {
        mockState.auditableBallots["election-1"]!.auditStatus = EBallotAuditStatus.AUDITED
        const {router} = renderRoute(<ReviewScreen />, "review")

        await waitFor(() => expect(router.state.location.pathname).toBe(`${ELECTION_PATH}/vote`))
    })
})

describe("published summaries before ballot downloads", () => {
    it("shows mandatory acknowledgement before any complete ballot is loaded", async () => {
        mockDisableAuth = false
        mockState.ballotStyles = {}
        mockState.electionEvent = {
            "event-1": {
                id: "event-1",
                presentation: {materials: {policy: "mandatory_for_voting"}},
            } as any,
        }
        renderRoute(<SupportMaterialsScreen />, "materials")
        expect(
            await screen.findByRole("checkbox", {name: "materials.mandatory.checkboxLabel"})
        ).toBeInTheDocument()
        expect(
            screen.getByRole("button", {name: "materials.mandatory.continueButton"})
        ).toBeVisible()
    })

    const setRemainingElection = (channel: "online" | "kiosk" | "early", remainingOpen = true) => {
        mockDisableAuth = false
        mockIsKiosk = channel === "kiosk"
        const status = {
            voting_status: channel === "online" ? "OPEN" : "NOT_STARTED",
            kiosk_voting_status: channel === "kiosk" ? "OPEN" : "CLOSED",
            early_voting_status: channel === "early" ? "OPEN" : "CLOSED",
        }
        const election = {
            ...mockState.elections["election-1"]!,
            num_allowed_revotes: 1,
            status,
            voting_channels: {online: true, kiosk: true},
        }
        mockState.castVotes = {
            "election-1": [
                {
                    id: "cast-1",
                    tenant_id: "tenant-1",
                    election_event_id: "event-1",
                    election_id: "election-1",
                    status: "valid" as any,
                },
            ],
        }
        mockVoterContext = {
            loading: false,
            data: {
                sequent_backend_election: [
                    election,
                    {
                        ...election,
                        id: "election-2",
                        status: remainingOpen
                            ? status
                            : {
                                  voting_status: "CLOSED",
                                  kiosk_voting_status: "CLOSED",
                                  early_voting_status: "CLOSED",
                              },
                    },
                ],
                sequent_backend_election_event: [{id: "event-1", status}],
            },
            summaries: {
                "election-2": {area_presentation: {allow_early_voting: "allow_early_voting"}},
            },
        }
        // The remaining election has neither a complete ballot nor a Redux record.
        expect(mockState.ballotStyles["election-2"]).toBeUndefined()
        expect(mockState.elections["election-2"]).toBeUndefined()
    }

    it.each(["online", "kiosk", "early"] as const)(
        "keeps the voter in the chooser for an unvisited %s election",
        async (channel) => {
            setRemainingElection(channel)
            const {router} = renderRoute(<ConfirmationScreen />, "confirmation")
            await userEvent
                .setup()
                .click(await screen.findByRole("button", {name: "confirmationScreen.finishButton"}))
            expect(mockLogout).not.toHaveBeenCalled()
            expect(router.state.location.pathname).toContain("election-chooser")
        }
    )

    it.each(["online", "kiosk", "early"] as const)(
        "finishes when the remaining %s election is closed",
        async (channel) => {
            setRemainingElection(channel, false)
            renderRoute(<ConfirmationScreen />, "confirmation")
            await userEvent
                .setup()
                .click(await screen.findByRole("button", {name: "confirmationScreen.finishButton"}))
            expect(mockLogout).toHaveBeenCalledTimes(1)
        }
    )

    it("counts earlier bootstrap votes together with the just-completed cast", async () => {
        setRemainingElection("online")
        mockVoterContext.data.cast_votes = [
            {id: "earlier-B", election_id: "election-2", status: "valid"},
        ]
        renderRoute(<ConfirmationScreen />, "confirmation")
        await userEvent
            .setup()
            .click(await screen.findByRole("button", {name: "confirmationScreen.finishButton"}))
        expect(mockLogout).toHaveBeenCalledTimes(1)
    })

    it("does not double-count the same vote in bootstrap and local state", async () => {
        setRemainingElection("online", false)
        mockVoterContext.data.sequent_backend_election[0].num_allowed_revotes = 2
        mockVoterContext.data.cast_votes = mockState.castVotes["election-1"]
        const {router} = renderRoute(<ConfirmationScreen />, "confirmation")
        await userEvent
            .setup()
            .click(await screen.findByRole("button", {name: "confirmationScreen.finishButton"}))
        expect(mockLogout).not.toHaveBeenCalled()
        expect(router.state.location.pathname).toContain("election-chooser")
    })

    it("waits for eligibility instead of logging out on a slow download", async () => {
        mockDisableAuth = false
        mockVoterContext = {loading: true}
        renderRoute(<ConfirmationScreen />, "confirmation")
        expect(
            await screen.findByRole("button", {name: "confirmationScreen.finishButton"})
        ).toBeDisabled()
        expect(mockLogout).not.toHaveBeenCalled()
    })

    it.each(["online", "kiosk", "early"] as const)(
        "retries a failed %s eligibility check without losing the receipt or casting again",
        async (channel) => {
            setRemainingElection(channel)
            const recoveredContext = mockVoterContext
            const retry = jest.fn()
            let completeRetry!: () => void
            const pendingRetry = new Promise<void>((resolve) => {
                completeRetry = resolve
            })
            const Harness = () => {
                const [phase, setPhase] = React.useState("error")
                retry.mockImplementation(async () => {
                    setPhase("loading")
                    await pendingRetry
                    setPhase("ready")
                })
                mockVoterContext =
                    phase === "ready"
                        ? recoveredContext
                        : {
                              loading: phase === "loading",
                              error: phase === "error" ? new Error("download failed") : undefined,
                              retry,
                          }
                return <ConfirmationScreen />
            }
            const {router} = renderRoute(<Harness />, "confirmation")
            expect(await screen.findByRole("alert")).toHaveTextContent(
                "confirmationScreen.remainingElectionsError"
            )
            expect(
                screen.getByRole("button", {name: "confirmationScreen.finishButton"})
            ).toBeDisabled()
            await userEvent
                .setup()
                .click(screen.getByRole("button", {name: "confirmationScreen.retryButton"}))
            expect(retry).toHaveBeenCalledTimes(1)
            expect(screen.getByText("a11y.loading")).toBeInTheDocument()
            expect(
                screen.getAllByRole("link", {name: new RegExp(BALLOT_ID.slice(0, 8))})[0]
            ).toHaveAttribute("href", expect.stringContaining(BALLOT_ID))
            expect(
                screen.getByRole("button", {name: "confirmationScreen.finishButton"})
            ).toBeDisabled()
            await act(async () => {
                completeRetry()
            })
            await waitFor(() =>
                expect(
                    screen.getByRole("button", {name: "confirmationScreen.finishButton"})
                ).toBeEnabled()
            )
            expect(screen.queryByRole("alert")).toBeNull()
            expect(
                screen.getAllByRole("link", {name: new RegExp(BALLOT_ID.slice(0, 8))})[0]
            ).toHaveAttribute("href", expect.stringContaining(BALLOT_ID))
            await userEvent
                .setup()
                .click(screen.getByRole("button", {name: "confirmationScreen.finishButton"}))
            expect(router.state.location.pathname).toContain("election-chooser")
            expect(mockLogout).not.toHaveBeenCalled()
            expect(mockInsertCastVote).not.toHaveBeenCalled()
        }
    )
})

it("keeps the current contest page throughout a refresh of the same published ballot", async () => {
    mockDisableAuth = false
    const style = mockState.ballotStyles["election-1"]!
    store.dispatch(setBallotStyle(style))
    let beginRefresh!: () => void
    let finishRefresh!: () => void
    const Boundary = () => {
        const [loading, setLoading] = React.useState(false)
        const [revision, setRevision] = React.useState(0)
        beginRefresh = () => setLoading(true)
        finishRefresh = () => {
            setRevision((value) => value + 1)
            setLoading(false)
        }
        const data = React.useMemo(
            () => ({
                sequent_backend_election: [],
                sequent_backend_election_event: [],
                sequent_backend_ballot_style: [
                    {...style, ballot_eml: JSON.stringify(style.ballot_eml)},
                ],
            }),
            [revision]
        )
        mockVoterContext = loading ? {loading: true} : {data, loading: false}
        return <PublishedBallot />
    }
    const router = createMemoryRouter(
        [
            {
                path: "/tenant/:tenantId/event/:eventId/election/:electionId",
                element: <Boundary />,
                children: [{path: "vote", element: <VotingScreen />, action: () => null}],
            },
        ],
        {initialEntries: [ELECTION_PATH + "/vote"]}
    )
    const view = render(
        <ThemeProvider theme={theme}>
            <RouterProvider router={router} />
        </ThemeProvider>
    )
    await screen.findByRole("heading", {name: "First contest"})
    await userEvent.setup().click(screen.getByRole("button", {name: "votingScreen.reviewButton"}))
    expect(screen.getByRole("heading", {name: "Second contest"})).toBeVisible()
    act(() => beginRefresh())
    expect(screen.getByRole("heading", {name: "Second contest"})).toBeVisible()
    act(() => finishRefresh())
    expect(screen.getByRole("heading", {name: "Second contest"})).toBeVisible()
    expect(store.getState().ballotStyles["election-1"]).toBe(style)
    expect(mockLogout).not.toHaveBeenCalled()
    expect(mockInsertCastVote).not.toHaveBeenCalled()
    view.unmount()
    store.dispatch(clearVoterSession())
})

describe("screen-capture deterrents", () => {
    let hasFocus: jest.SpyInstance
    const withPolicy = (policy: EScreenCapturePolicy) => {
        const ballotEml = mockState.ballotStyles["election-1"]!.ballot_eml
        ballotEml.election_event_presentation = {
            ...ballotEml.election_event_presentation,
            screen_capture_policy: policy,
        } as IElectionEventPresentation
    }
    const SCREENS: Record<string, () => React.ReactElement> = {
        start: () => <StartScreen />,
        vote: () => <VotingScreen />,
        review: () => <ReviewScreen />,
    }
    const printNotice = () => document.body.querySelector(":scope > .capture-print-notice")

    beforeEach(() => {
        hasFocus = jest.spyOn(document, "hasFocus").mockReturnValue(true)
    })
    afterEach(() => hasFocus.mockRestore())

    it.each(["vote", "review"])("guards the %s screen without repeating the notice", (path) => {
        withPolicy(EScreenCapturePolicy.WARN_AND_MASK)
        renderRoute(SCREENS[path](), path)
        expect(screen.queryByRole("note")).toBeNull()
        expect(screen.getByTestId("capture-watermark")).toBeInTheDocument()
        expect(printNotice()).toHaveTextContent("captureProtection.printBlocked")
    })

    it("tells the voter before the ballot, without guarding the start screen", () => {
        withPolicy(EScreenCapturePolicy.WARN_AND_MASK)
        renderRoute(<StartScreen />, "start")
        expect(screen.getByRole("note")).toHaveTextContent("captureProtection.notice.title")
        expect(screen.queryByTestId("capture-watermark")).toBeNull()
        expect(printNotice()).toBeNull()
    })

    it("leaves the audit screen printing its audited ballot", () => {
        withPolicy(EScreenCapturePolicy.WARN_AND_MASK)
        const print = jest.spyOn(window, "print").mockImplementation(() => undefined)
        renderRoute(<AuditScreen />, "audit")
        fireEvent.click(screen.getByRole("button", {name: "auditScreen.printButton"}))
        expect(print).toHaveBeenCalledTimes(1)
        expect(printNotice()).toBeNull()
        expect(screen.queryByTestId("capture-watermark")).toBeNull()
        print.mockRestore()
    })

    it.each(Object.keys(SCREENS))("changes nothing on the %s screen without a policy", (path) => {
        renderRoute(SCREENS[path](), path)
        expect(screen.queryByRole("note")).toBeNull()
        expect(screen.queryByTestId("capture-watermark")).toBeNull()
        expect(printNotice()).toBeNull()
    })
})
