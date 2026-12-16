// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// Walks the voting screens with the browser's own history. The routes, their
// actions, the store and the encryption hook are the real ones; the ballot
// encryption is WASM, which jest can't load, so a stand-in gives every
// encryption a new ballot id and decodes it back to the encrypted choices.

import React from "react"
import {act, render, screen, waitFor} from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import {ThemeProvider} from "@mui/material/styles"
import {Provider} from "react-redux"
import {createBrowserRouter, RouterProvider} from "react-router-dom"
import type {BallotSelection, IAuditableSingleBallot, IContest} from "@sequentech/ui-core"
import theme from "../../../ui-essentials/src/services/theme"
import {ELECTION_WITH_INVALID} from "../fixtures/election"
import {
    selectBallotSelectionQuestion,
    setBallotSelectionVoteChoice,
} from "../store/ballotSelections/ballotSelectionsSlice"
import type {IBallotStyle} from "../store/ballotStyles/ballotStylesSlice"
import {useAppDispatch, useAppSelector} from "../store/hooks"
import {clearVoterSession, store} from "../store/store"
import {electionRoutes} from "./electionRoutes"

jest.mock("react-i18next", () => ({
    Trans: ({i18nKey}: {i18nKey: string}) => i18nKey,
    useTranslation: () => ({
        t: (key: string, values?: {ballotId?: string}) =>
            key === "ballotHash" ? `Ballot ID: ${values?.ballotId}` : key,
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
    hashBallot: (ballot: IAuditableSingleBallot) => ballot.ballot_hash,
}))
jest.mock(
    "@sequentech/ui-essentials",
    () => {
        const component = (path: string) =>
            jest.requireActual(`../../../ui-essentials/src/components/${path}`)
        return {
            ...component("ConfirmationActions/ConfirmationActions"),
            ...component("BallotHash/BallotHash"),
            ...component("WarnBox/WarnBox"),
            BallotHash: component("BallotHash/BallotHash").default,
            DecorativeIconBox: component("Icon/DecorativeIconBox").default,
            Dialog: component("Dialog/Dialog").default,
            Icon: component("Icon/Icon").default,
            IconButton: component("IconButton/IconButton").default,
            InfoDataBox: component("InfoDataBox/InfoDataBox").default,
            PageLimit: component("PageLimit/PageLimit").default,
            QRCode: component("QRCode/QRCode").default,
            VisuallyHidden: component("VisuallyHidden/VisuallyHidden").default,
            WarnBox: component("WarnBox/WarnBox").default,
            theme: jest.requireActual("../../../ui-essentials/src/services/theme").default,
        }
    },
    {virtual: true}
)
jest.mock("../providers/AuthContextProvider", () => ({
    AuthContext: jest.requireActual<typeof React>("react").createContext({
        logout: () => mockLogout(),
        isKiosk: () => false,
        isGoldUser: () => false,
    }),
}))
jest.mock("../providers/SettingsContextProvider", () => ({
    SettingsContext: jest.requireActual<typeof React>("react").createContext({
        globalSettings: {DISABLE_AUTH: false},
    }),
}))
jest.mock("../hooks/useVoterContext", () => ({useVoterContext: () => mockVoterContext}))
jest.mock("@apollo/client/react", () => ({
    useMutation: () => [mockInsertCastVote],
    useQuery: () => ({startPolling: jest.fn(), stopPolling: jest.fn()}),
}))
jest.mock("../services/BallotService", () => ({
    provideBallotService: () => ({
        encryptBallotSelection: (selection: BallotSelection, config: unknown) => ({
            config,
            ballot_hash: `ballot-${++mockEncryptedBallots}`,
            contests: [JSON.stringify(selection)],
        }),
        decodeAuditableBallot: ({contests}: IAuditableSingleBallot) => JSON.parse(contests[0]),
        hashBallot: ({ballot_hash}: IAuditableSingleBallot) => ballot_hash,
        toHashableBallot: ({contests}: IAuditableSingleBallot) => ({contests}),
        interpretContestSelection: (selection: BallotSelection) => selection,
    }),
}))
// The choices of a contest as plain radio buttons, on the real store.
jest.mock("../components/Question/Question", () => ({
    Question: function MockQuestion({
        ballotStyle,
        question,
        isReview,
    }: {
        ballotStyle: IBallotStyle
        question: IContest
        isReview: boolean
    }) {
        const dispatch = useAppDispatch()
        const selection = useAppSelector(
            selectBallotSelectionQuestion(ballotStyle.election_id, question.id)
        )
        const choose = (chosenId: string) =>
            question.candidates.forEach(({id}) =>
                dispatch(
                    setBallotSelectionVoteChoice({
                        ballotStyle,
                        contestId: question.id,
                        voteChoice: {id, selected: id === chosenId ? 0 : -1},
                    })
                )
            )
        return question.candidates.map(({id, name}) => (
            <label key={id}>
                <input
                    type="radio"
                    disabled={isReview}
                    checked={selection?.choices.some((c) => c.id === id && c.selected > -1)}
                    onChange={() => choose(id)}
                />
                {name}
            </label>
        ))
    },
    contestTitleId: (contestId: string) => `contest-${contestId}-title`,
}))
jest.mock("../components/Stepper", () => ({__esModule: true, default: () => null}))

const SCOPE = {tenant_id: "tenant-1", election_event_id: "event-1", election_id: "election-1"}
const EVENT_PATH = "/tenant/tenant-1/event/event-1"
const VOTE_PATH = `${EVENT_PATH}/election/election-1/vote`
const REVIEW_PATH = `${EVENT_PATH}/election/election-1/review`
const AUDIT_PATH = `${EVENT_PATH}/election/election-1/audit`
const CONFIRMATION_PATH = `${EVENT_PATH}/election/election-1/confirmation`

const NEXT = "votingScreen.reviewButton"
const EDIT = "reviewScreen.backButton"
const AUDIT = "reviewScreen.auditButton"
const CONFIRM_AUDIT = "reviewScreen.auditBallotHelpDialog.ok"
const CAST = "reviewScreen.castBallotButton"

const [CONTEST] = ELECTION_WITH_INVALID.contests
const BALLOT_EML = {
    ...ELECTION_WITH_INVALID,
    ...SCOPE,
    contests: [
        {
            ...CONTEST,
            ...SCOPE,
            candidates: ["Alice", "Bob"].map((name) => ({
                ...CONTEST.candidates[0],
                id: name,
                name,
            })),
        },
    ],
}
const mockVoterContext = {
    loading: false,
    data: {
        sequent_backend_election: [{...SCOPE, id: "election-1", name: "Mayor"}],
        sequent_backend_election_event: [{...SCOPE, id: "event-1"}],
        sequent_backend_ballot_style: [
            {...SCOPE, id: "style-1", ballot_eml: JSON.stringify(BALLOT_EML)},
        ],
        sequent_backend_cast_vote: [],
    },
}

interface ICastVariables {
    electionId: string
    ballotId: string
    content: string
}

const mockLogout = jest.fn()
const mockInsertCastVote = jest.fn()
let mockEncryptedBallots = 0
let router: ReturnType<typeof createBrowserRouter>

/** What was sent to the server: each ballot's id and the choices inside it. */
const getCastBallots = () =>
    mockInsertCastVote.mock.calls.map(([{variables}]: [{variables: ICastVariables}]) => {
        const selection: BallotSelection = JSON.parse(JSON.parse(variables.content).contests[0])
        return {
            ballotId: variables.ballotId,
            choices: selection.flatMap(({choices}) =>
                choices.filter(({selected}) => selected > -1).map(({id}) => id)
            ),
        }
    })

const press = async (name: string) =>
    userEvent.setup().click(await screen.findByRole("button", {name}))

const choose = async (name: string) =>
    userEvent.setup().click(await screen.findByRole("radio", {name}))

/** Presses the browser's own button. Returns the page the history led to. */
const pressBrowser = async (direction: "back" | "forward"): Promise<string> => {
    let landed = ""
    await act(async () => {
        const arrival = new Promise<void>((resolve) =>
            window.addEventListener(
                "popstate",
                () => {
                    landed = window.location.pathname
                    resolve()
                },
                {once: true}
            )
        )
        window.history[direction]()
        await arrival
    })
    return landed
}

const expectPage = (path: string) => waitFor(() => expect(window.location.pathname).toBe(path))

const expectVoting = async (choice: string) => {
    await expectPage(VOTE_PATH)
    expect(await screen.findByRole("button", {name: NEXT})).toBeInTheDocument()
    expect(screen.getByRole("radio", {name: choice})).toBeChecked()
    expect(screen.queryByRole("button", {name: CAST})).not.toBeInTheDocument()
}

const expectReview = async (ballotId: string, choice: string) => {
    await expectPage(REVIEW_PATH)
    expect(await screen.findByText("reviewScreen.title")).toBeInTheDocument()
    expect(screen.getByText(`Ballot ID: ${ballotId}`)).toBeInTheDocument()
    expect(screen.getByRole("radio", {name: choice})).toBeChecked()
    expect(screen.getByRole("button", {name: CAST})).toBeEnabled()
}

const expectConfirmation = async (ballotId: string) => {
    await expectPage(CONFIRMATION_PATH)
    expect(await screen.findByText("confirmationScreen.title")).toBeInTheDocument()
    expect(await screen.findByText(`Ballot ID: ${ballotId}`)).toBeInTheDocument()
    expect(screen.queryByRole("button", {name: CAST})).not.toBeInTheDocument()
    expect(screen.queryByRole("button", {name: AUDIT})).not.toBeInTheDocument()
}

beforeAll(() => {
    // The route actions read it, and the polyfilled Request doesn't have it.
    Request.prototype.formData ??= async function (this: Request) {
        const formData = new FormData()
        new URLSearchParams(await this.text()).forEach((value, key) => formData.append(key, value))
        return formData
    }
})

beforeEach(async () => {
    jest.clearAllMocks()
    mockInsertCastVote.mockImplementation(async ({variables}: {variables: ICastVariables}) => ({
        data: {insert_cast_vote: {...SCOPE, id: `cast-vote-${variables.ballotId}`}},
    }))
    mockEncryptedBallots = 0
    sessionStorage.clear()
    store.dispatch(clearVoterSession())
    window.history.pushState(null, "", VOTE_PATH)
    router = createBrowserRouter([
        {path: "/tenant/:tenantId/event/:eventId", children: [electionRoutes]},
    ])
    render(
        <Provider store={store}>
            <ThemeProvider theme={theme}>
                <RouterProvider router={router} />
            </ThemeProvider>
        </Provider>
    )
    await choose("Alice")
    await press(NEXT)
    await expectReview("ballot-1", "Alice")
})

afterEach(() => {
    router.dispose()
    expect(mockLogout).not.toHaveBeenCalled()
})

describe("the browser history around an encrypted ballot", () => {
    it("encrypts an audited ballot again before it can be cast", async () => {
        await press(AUDIT)
        await press(CONFIRM_AUDIT)
        await expectPage(AUDIT_PATH)
        expect(await screen.findByText("auditScreen.title")).toBeInTheDocument()
        expect(screen.getByText("Ballot ID: ballot-1")).toBeInTheDocument()

        expect(await pressBrowser("back")).toBe(REVIEW_PATH)
        await expectVoting("Alice")

        await press(NEXT)
        await expectReview("ballot-2", "Alice")
        await press(CAST)
        await expectConfirmation("ballot-2")
        expect(getCastBallots()).toEqual([{ballotId: "ballot-2", choices: ["Alice"]}])
    })

    it.each([
        {
            route: "Back and then Forward",
            leave: async () => expect(await pressBrowser("back")).toBe(VOTE_PATH),
            returnToReview: () => pressBrowser("forward"),
        },
        {
            route: "Edit ballot and then Back",
            leave: () => userEvent.setup().click(screen.getByRole("link", {name: EDIT})),
            returnToReview: () => pressBrowser("back"),
        },
    ])(
        "encrypts the new choice when it changed between $route",
        async ({leave, returnToReview}) => {
            await leave()
            await expectVoting("Alice")
            await choose("Bob")

            expect(await returnToReview()).toBe(REVIEW_PATH)
            await expectVoting("Bob")
            expect(mockInsertCastVote).not.toHaveBeenCalled()

            await press(NEXT)
            await expectReview("ballot-2", "Bob")
            await press(CAST)
            await expectConfirmation("ballot-2")
            expect(getCastBallots()).toEqual([{ballotId: "ballot-2", choices: ["Bob"]}])
        }
    )

    it("keeps the ballot when the choice did not change", async () => {
        expect(await pressBrowser("back")).toBe(VOTE_PATH)
        await expectVoting("Alice")

        expect(await pressBrowser("forward")).toBe(REVIEW_PATH)
        await expectReview("ballot-1", "Alice")
        await press(CAST)
        await expectConfirmation("ballot-1")
        expect(getCastBallots()).toEqual([{ballotId: "ballot-1", choices: ["Alice"]}])
    })

    it("returns to the confirmation once the ballot is cast", async () => {
        await press(CAST)
        await expectConfirmation("ballot-1")

        expect(await pressBrowser("back")).toBe(REVIEW_PATH)
        await expectConfirmation("ballot-1")
        expect(getCastBallots()).toEqual([{ballotId: "ballot-1", choices: ["Alice"]}])
    })
})
