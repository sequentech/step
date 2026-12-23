// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {act, render, screen, waitFor, within} from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import {ThemeProvider} from "@mui/material/styles"
import {createMemoryRouter, RouterProvider} from "react-router-dom"
import {
    ECastVoteGoldLevelPolicy,
    EConsolidatedReportPolicy,
    EVotingPortalAuditButtonCfg,
} from "@sequentech/ui-core"
import type {
    BallotSelection,
    IAuditableBallot,
    IContest,
    IElection,
    IVotingScreenBackPolicy,
} from "@sequentech/ui-core"
import theme from "../../../ui-essentials/src/services/theme"
import {ELECTION_WITH_INVALID} from "../fixtures/election"
import {RootState, store, clearVoterSession} from "../store/store"
import {setBallotStyle} from "../store/ballotStyles/ballotStylesSlice"
import {clearIsVoted} from "../store/extra/extraSlice"
import auditableBallotsReducer, {
    EBallotAuditStatus,
} from "../store/auditableBallots/auditableBallotsSlice"
import confirmationScreenDataReducer, {
    setConfirmationScreenData,
} from "../store/castVotes/confirmationScreenDataSlice"
import {BALLOT_DATA_KEY} from "../store/castVotes/sessionBallotData"
import VotingScreen from "./VotingScreen"
import StartScreen from "./StartScreen"
import AuditScreen from "./AuditScreen"
import {ReviewScreen} from "./ReviewScreen"
import ConfirmationScreen from "./ConfirmationScreen"
import SupportMaterialsScreen from "./SupportMaterialsScreen"
import PublishedBallot from "./PublishedBallot"

jest.mock("react-i18next", () => ({
    Trans: ({i18nKey}: {i18nKey: string}) => i18nKey,
    useTranslation: () => ({
        t: (key: string, values?: {ballotId?: string}) =>
            key === "ballotHash" ? `Ballot ID: ${values?.ballotId?.slice(0, 8)}` : key,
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
jest.mock(
    "@sequentech/ui-essentials",
    () => ({
        PageLimit: jest.requireActual("../../../ui-essentials/src/components/PageLimit/PageLimit")
            .default,
        Icon: jest.requireActual("../../../ui-essentials/src/components/Icon/Icon").default,
        IconButton: jest.requireActual(
            "../../../ui-essentials/src/components/IconButton/IconButton"
        ).default,
        DecorativeIconBox: jest.requireActual(
            "../../../ui-essentials/src/components/Icon/DecorativeIconBox"
        ).default,
        VisuallyHidden: jest.requireActual(
            "../../../ui-essentials/src/components/VisuallyHidden/VisuallyHidden"
        ).default,
        ...jest.requireActual(
            "../../../ui-essentials/src/components/ConfirmationActions/ConfirmationActions"
        ),
        BallotHash: jest.requireActual(
            "../../../ui-essentials/src/components/BallotHash/BallotHash"
        ).default,
        BallotHashCopyButton: jest.requireActual(
            "../../../ui-essentials/src/components/BallotHash/BallotHash"
        ).BallotHashCopyButton,
        theme: jest.requireActual("../../../ui-essentials/src/services/theme").default,
        Dialog: () => null,
        WarnBox: jest.requireActual("../../../ui-essentials/src/components/WarnBox/WarnBox")
            .default,
        EWarnBoxAnnouncement: jest.requireActual(
            "../../../ui-essentials/src/components/WarnBox/WarnBox"
        ).EWarnBoxAnnouncement,
        InfoDataBox: jest.requireActual(
            "../../../ui-essentials/src/components/InfoDataBox/InfoDataBox"
        ).default,
        QRCode: jest.requireActual("../../../ui-essentials/src/components/QRCode/QRCode").default,
    }),
    {virtual: true}
)
jest.mock("../store/hooks", () => ({
    useAppSelector: (selector: (state: RootState) => unknown) => selector(mockState),
    useAppDispatch: () => mockDispatch,
}))
jest.mock("../providers/AuthContextProvider", () => ({
    AuthContext: jest.requireActual<typeof React>("react").createContext({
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
    }),
}))
jest.mock("../hooks/useEncryptBallotForReview", () => ({
    useEncryptBallotForReview: () => ({encryptAndStoreBallot: jest.fn()}),
}))
jest.mock("../hooks/root-back-link", () => ({
    useRootBackLink: () => "/tenant/tenant-1/event/event-1/election-chooser",
}))
jest.mock("../hooks/public-document-url", () => ({
    useGetPublicDocumentUrl: () => ({getDocumentUrl: jest.fn()}),
}))
jest.mock("../components/Question/Question", () => ({
    Question: ({question}: {question: IContest}) => <h2>{question.name}</h2>,
}))
jest.mock("../components/Stepper", () => ({__esModule: true, default: () => null}))
jest.mock("../components/SupportMaterial/SupportMaterial", () => ({SupportMaterial: () => null}))
jest.mock("../hooks/useVoterContext", () => ({useVoterContext: () => mockVoterContext}))
jest.mock("@apollo/client/react", () => ({
    useMutation: () => [mockInsertCastVote],
    useQuery: () => ({
        data: mockElectionQueryData,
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
let mockIsGoldUser = false
let mockDisableAuth = true
const mockDecodeBallot = jest.fn<BallotSelection | null | undefined, []>()
const mockInterpretSelection = jest.fn<BallotSelection, []>()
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
const CAST_BUTTON = "reviewScreen.castBallotButton"
const decodeError = (): never => {
    throw new Error("The ballot can't be decoded")
}
const ELECTION_PATH = "/tenant/tenant-1/event/event-1/election/election-1"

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
                      auditStatus: EBallotAuditStatus.PREPARED,
                  },
              },
        confirmationScreenData: storedConfirmation
            ? {
                  "election-1": {ballotId: BALLOT_ID, isDemo: true},
              }
            : {},
    }
}

const renderRoute = (element: React.ReactElement, path: string) => {
    const router = createMemoryRouter(
        [
            {
                path: "/tenant/:tenantId/event/:eventId/election/:electionId/*",
                element,
                action: () => null,
            },
            {
                path: "/tenant/:tenantId/event/:eventId/election-chooser",
                element: <div>Chooser</div>,
            },
        ],
        {initialEntries: [`${ELECTION_PATH}/${path}?preview=true`]}
    )
    const view = render(
        <ThemeProvider theme={theme}>
            <RouterProvider router={router} />
        </ThemeProvider>
    )
    return {...view, router}
}

beforeEach(() => {
    jest.clearAllMocks()
    mockDispatch.mockReset()
    mockInsertCastVote.mockResolvedValue({data: {insert_cast_vote: {id: "cast-vote-1"}}})
    mockReauthWithGold.mockResolvedValue(undefined)
    mockIsGoldUser = false
    mockDisableAuth = true
    // The ballot holds the selections on the screen unless a test says otherwise.
    mockDecodeBallot.mockReset()
    mockInterpretSelection.mockReset()
    mockInterpretSelection.mockReturnValue([])
    mockDecodeBallot.mockImplementation(() => mockState.ballotSelections["election-1"])
    mockIsKiosk = false
    mockVoterContext = {loading: false}
    mockElectionQueryData = undefined
    sessionStorage.clear()
    setUpState()
})

afterEach(() => sessionStorage.clear())

describe("contest external-ID CSS hooks", () => {
    it.each(["vote", "review"])(
        "preserves legacy classes and sanitizes external IDs on %s",
        (path) => {
            const contests = mockState.ballotStyles["election-1"].ballot_eml.contests
            const externalIds = ["1001", " A /B_2- ", undefined, null, "", " / ", "x".repeat(50)]
            mockState.ballotStyles["election-1"].ballot_eml.contests = externalIds.map(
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
        const contests = mockState.ballotStyles["election-1"].ballot_eml.contests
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

describe("admin-portal preview of a publication made after key generation", () => {
    beforeEach(() => {
        // The ballot style has keys and is not marked as demo. A preview runs
        // with authentication disabled and leaves a flag in session storage.
        mockDisableAuth = true
        sessionStorage.setItem("isDemo", "true")
        expect(mockState.ballotStyles["election-1"]!.ballot_eml.public_key?.is_demo).toBe(false)
    })

    it("does not send the ballot when casting from Review", async () => {
        renderRoute(<ReviewScreen />, "review")
        await userEvent
            .setup()
            .click(screen.getByRole("button", {name: "reviewScreen.castBallotButton"}))
        await waitFor(() =>
            expect(mockDispatch).toHaveBeenCalledWith(
                expect.objectContaining({type: "castVotes/addCastVotes"})
            )
        )
        expect(mockInsertCastVote).not.toHaveBeenCalled()
    })

    it("shows the demo confirmation: no ballot locator link and no receipt", async () => {
        const user = userEvent.setup()
        renderRoute(<ConfirmationScreen />, "confirmation")
        const links = screen.getAllByTestId("ballot-id")
        expect(links.length).toBeGreaterThan(0)
        for (const link of links) {
            expect(link.getAttribute("href") ?? "").not.toContain("ballot-locator")
            expect(link).not.toHaveAttribute("target")
        }
        const print = screen.getByRole("button", {name: "confirmationScreen.printButton"})
        await user.click(print)
        expect(mockInsertCastVote).not.toHaveBeenCalled()
        // The demo dialog can be opened again: the button is not left loading.
        expect(print).toBeEnabled()
    })

    it("never skips a real cast because of a leftover preview flag", async () => {
        mockDisableAuth = false
        renderRoute(<ReviewScreen />, "review")
        await userEvent
            .setup()
            .click(screen.getByRole("button", {name: "reviewScreen.castBallotButton"}))
        await waitFor(() => expect(mockInsertCastVote).toHaveBeenCalledTimes(1))
    })
})

describe("demo election with gold reauthentication", () => {
    it("keeps the demo flag and the ballot ID across the reauthentication", async () => {
        mockDisableAuth = false
        mockState.ballotStyles["election-1"]!.ballot_eml.public_key!.is_demo = true
        const election = mockState.elections["election-1"]!
        const presentation = {
            ...election.presentation,
            consolidated_report_policy: EConsolidatedReportPolicy.DO_NOT_GENERATE,
            cast_vote_gold_level: ECastVoteGoldLevelPolicy.GOLD_LEVEL,
        }
        election.presentation = presentation
        const review = renderRoute(<ReviewScreen />, "review")
        await userEvent
            .setup()
            .click(screen.getByRole("button", {name: "reviewScreen.castBallotButton"}))
        await waitFor(() => expect(mockReauthWithGold).toHaveBeenCalledTimes(1))
        expect(JSON.parse(sessionStorage.getItem(BALLOT_DATA_KEY)!)).toMatchObject({isDemo: true})
        expect(mockInsertCastVote).not.toHaveBeenCalled()
        review.unmount()

        // The reauthentication reload empties the store.
        mockState = store.getState()
        mockIsGoldUser = true
        mockElectionQueryData = {
            sequent_backend_election: [
                {id: election.id, presentation, status: {voting_status: "open"}},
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
        const recoveredReview = renderRoute(<ReviewScreen />, "review")
        await waitFor(() =>
            expect(mockState.confirmationScreenData["election-1"]).toMatchObject({
                ballotId: BALLOT_ID,
                isDemo: true,
            })
        )
        expect(mockInsertCastVote).not.toHaveBeenCalled()
        expect(sessionStorage.getItem(BALLOT_DATA_KEY)).toBeNull()
        recoveredReview.unmount()

        const {router} = renderRoute(<ConfirmationScreen />, "confirmation")
        expect(screen.getByText(BALLOT_ID)).toBeInTheDocument()
        expect(router.state.location.pathname).toBe(`${ELECTION_PATH}/confirmation`)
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
        expect(row.querySelector(".ballot-id-value-mobile")).toBeInTheDocument()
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
        expect(getComputedStyle(help).marginLeft).toBe(visible ? "0px" : "16px")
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
            await user.click(screen.getByRole("button", {name: "reviewScreen.copyBallotId"}))
            expect(writeText).toHaveBeenCalledWith(BALLOT_ID)
            expect(
                screen.getByRole("button", {name: "reviewScreen.ballotIdCopied"})
            ).toBeInTheDocument()
        }
    )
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
        mockVoterContext.data.sequent_backend_cast_vote = [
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
        mockVoterContext.data.sequent_backend_cast_vote = mockState.castVotes["election-1"]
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
            expect(screen.getAllByTestId("ballot-id")[0]).toHaveTextContent(BALLOT_ID)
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
            expect(screen.getAllByTestId("ballot-id")[0]).toHaveTextContent(BALLOT_ID)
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
        ["decoding fails", () => mockDecodeBallot.mockImplementation(decodeError)],
        ["decoding returns nothing", () => mockDecodeBallot.mockReturnValue(null)],
    ])("is not offered for casting when %s", async (_, setUpDecoding) => {
        mockState.ballotSelections = {"election-1": selectionOf(0)}
        setUpDecoding()
        const {router} = renderRoute(<ReviewScreen />, "review")

        await waitFor(() => expect(router.state.location.pathname).toBe(`${ELECTION_PATH}/vote`))
        expect(screen.queryByRole("button", {name: CAST_BUTTON})).toBeNull()
    })
})

describe("a ballot that was audited or cast", () => {
    // Applies the dispatched actions, so one screen's change reaches the next.
    const applyDispatches = () =>
        mockDispatch.mockImplementation((action) => {
            mockState = {
                ...mockState,
                auditableBallots: auditableBallotsReducer(mockState.auditableBallots, action),
                confirmationScreenData: confirmationScreenDataReducer(
                    mockState.confirmationScreenData,
                    action
                ),
            }
        })

    it("is not offered for casting after the audit", async () => {
        applyDispatches()
        sessionStorage.setItem(BALLOT_DATA_KEY, "{}")
        const audit = renderRoute(<AuditScreen />, "audit")
        expect(screen.getByRole("button", {name: "auditScreen.downloadButton"})).toBeEnabled()
        // Nor is the copy kept for the gold re-authentication.
        expect(sessionStorage.getItem(BALLOT_DATA_KEY)).toBeNull()
        audit.unmount()

        const {router} = renderRoute(<ReviewScreen />, "review")
        await waitFor(() => expect(router.state.location.pathname).toBe(`${ELECTION_PATH}/vote`))
        expect(router.state.location.search).toBe("?preview=true")
        expect(screen.queryByRole("button", {name: CAST_BUTTON})).toBeNull()
        expect(mockInsertCastVote).not.toHaveBeenCalled()
    })

    it("returns to the start screen after auditing a declined ballot", async () => {
        mockState.auditableBallots["election-1"]!.auditStatus = EBallotAuditStatus.AUDITED
        mockState.extra = {...mockState.extra, declinedToVote: {"election-1": true}}
        const {router} = renderRoute(<ReviewScreen />, "review")

        await waitFor(() => expect(router.state.location.pathname).toBe(`${ELECTION_PATH}/start`))
    })

    it.each([
        ["a real vote", false],
        ["a demo vote", true],
    ])("can't be reviewed or audited once it is cast as %s", async (_, disableAuth) => {
        mockDisableAuth = disableAuth
        applyDispatches()
        const review = renderRoute(<ReviewScreen />, "review")
        await userEvent.setup().click(screen.getByRole("button", {name: CAST_BUTTON}))
        await waitFor(() =>
            expect(mockState.auditableBallots["election-1"]).toEqual({isBlankBallot: false})
        )
        expect(mockInsertCastVote).toHaveBeenCalledTimes(disableAuth ? 0 : 1)
        review.unmount()

        const confirmation = renderRoute(<ConfirmationScreen />, "confirmation")
        expect(screen.getAllByTestId("ballot-id")[0]).toHaveTextContent(BALLOT_ID)
        confirmation.unmount()

        const back = renderRoute(<ReviewScreen />, "review")
        await waitFor(() =>
            expect(back.router.state.location.pathname).toBe(`${ELECTION_PATH}/confirmation`)
        )
        expect(screen.queryByRole("button", {name: CAST_BUTTON})).toBeNull()
        back.unmount()

        const audit = renderRoute(<AuditScreen />, "audit")
        await waitFor(() =>
            expect(audit.router.state.location.pathname).toContain("election-chooser")
        )
    })

    // The selections outlive the ballot until the confirmation clears them, and
    // the encryption policy to read them with is gone.
    it("does not interpret the selections of a ballot that was just cast", async () => {
        applyDispatches()
        const review = renderRoute(<ReviewScreen />, "review")
        await userEvent.setup().click(screen.getByRole("button", {name: CAST_BUTTON}))
        await waitFor(() =>
            expect(mockState.auditableBallots["election-1"]).toEqual({isBlankBallot: false})
        )
        review.unmount()
        expect(mockState.ballotSelections["election-1"]).toBeDefined()
        mockInterpretSelection.mockClear()

        const {router} = renderRoute(<ReviewScreen />, "review")
        await waitFor(() =>
            expect(router.state.location.pathname).toBe(`${ELECTION_PATH}/confirmation`)
        )
        expect(mockInterpretSelection).not.toHaveBeenCalled()
    })

    it("can be cast again after a failed cast", async () => {
        mockDisableAuth = false
        applyDispatches()
        mockInsertCastVote.mockRejectedValueOnce(new Error("internal error"))
        const user = userEvent.setup()
        renderRoute(<ReviewScreen />, "review")

        await user.click(screen.getByRole("button", {name: CAST_BUTTON}))
        expect(await screen.findByRole("alert")).toBeInTheDocument()
        await user.click(screen.getByRole("button", {name: CAST_BUTTON}))
        await waitFor(() => expect(mockInsertCastVote).toHaveBeenCalledTimes(2))
    })
})
