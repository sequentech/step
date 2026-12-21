// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useContext} from "react"
import {render, screen} from "@testing-library/react"
import {MemoryRouter, Route, Routes} from "react-router-dom"
import {EScreenCapturePolicy} from "@sequentech/ui-core"
import {AuthContext, AuthContextValues} from "../../providers/AuthContextProvider"
import {CaptureGuard} from "./CaptureGuard"

// keycloak-js is an ES module jest can't load; the provider's own Keycloak is never created here.
jest.mock("keycloak-js", () => ({__esModule: true, default: jest.fn()}))
jest.mock("react-i18next", () => ({
    useTranslation: () => ({t: (key: string) => `text of ${key}`, i18n: {language: "en"}}),
}))
jest.mock("../../store/hooks", () => ({
    useAppSelector: (selector: () => unknown) => selector(),
}))
jest.mock("../../store/ballotStyles/ballotStylesSlice", () => ({
    selectFirstBallotStyle: () => mockBallotStyle,
}))
jest.mock("../../store/electionEvents/electionEventsSlice", () => ({
    selectElectionEventById: () => () => undefined,
}))

let mockBallotStyle: unknown

interface IVoter {
    tenantId: string
    eventId: string
    electionId: string
    userId: string
    username: string
    email: string
    firstName: string
    ballotStyleId: string
    ballotId: string
    now: string
}

const VOTERS: IVoter[] = [
    {
        tenantId: "tenant-a",
        eventId: "event-a",
        electionId: "election-a",
        userId: "8c5a3f0e-voter-a",
        username: "maria.santos",
        email: "maria@example.com",
        firstName: "Maria",
        ballotStyleId: "style-a",
        ballotId: "a1b2c3d4e5f60718",
        now: "2028-05-08T03:00:00Z",
    },
    {
        tenantId: "tenant-b",
        eventId: "event-b",
        electionId: "election-b",
        userId: "1f9e2d7c-voter-b",
        username: "jose.reyes",
        email: "jose@example.org",
        firstName: "Jose",
        ballotStyleId: "style-b",
        ballotId: "ffeeddccbbaa9988",
        now: "2028-05-09T21:45:17Z",
    },
]

/** A ballot ID on screen, where a mark that copied what the page shows would find it. */
const BallotIdOnScreen: React.FC<{ballotId: string}> = ({ballotId}) => {
    const {username} = useContext(AuthContext)
    return (
        <p data-testid="page">
            {username} {ballotId}
        </p>
    )
}

const watermarkFor = (voter: IVoter) => {
    jest.setSystemTime(new Date(voter.now))
    mockBallotStyle = {
        id: voter.ballotStyleId,
        ballot_eml: {
            id: voter.ballotStyleId,
            election_event_presentation: {
                screen_capture_policy: EScreenCapturePolicy.WARN_AND_MASK,
            },
        },
    }
    const auth = {
        isAuthenticated: true,
        userId: voter.userId,
        username: voter.username,
        email: voter.email,
        firstName: voter.firstName,
    } as AuthContextValues
    const view = render(
        <AuthContext.Provider value={auth}>
            <MemoryRouter
                initialEntries={[
                    `/tenant/${voter.tenantId}/event/${voter.eventId}/election/${voter.electionId}/vote`,
                ]}
            >
                <Routes>
                    <Route
                        path="/tenant/:tenantId/event/:eventId/election/:electionId/*"
                        element={
                            <>
                                <BallotIdOnScreen ballotId={voter.ballotId} />
                                <CaptureGuard />
                            </>
                        }
                    />
                </Routes>
            </MemoryRouter>
        </AuthContext.Provider>
    )
    expect(screen.getByTestId("page")).toHaveTextContent(voter.ballotId)
    const markup = screen.getByTestId("capture-watermark").outerHTML
    view.unmount()
    return markup
}

beforeEach(() => {
    jest.useFakeTimers()
    jest.spyOn(document, "hasFocus").mockReturnValue(true)
})

afterEach(() => {
    jest.useRealTimers()
    jest.restoreAllMocks()
})

test("the watermark is the same for every voter and ballot, and carries only its text", () => {
    const [first, second] = VOTERS.map(watermarkFor)
    expect(first).toBe(second)

    const holder = document.createElement("div")
    holder.innerHTML = first
    const lines = Array.from(holder.querySelectorAll("text")).map((line) => line.textContent)
    expect(lines.length).toBeGreaterThan(0)
    expect(new Set(lines)).toEqual(new Set(["text of captureProtection.watermark"]))
    expect(holder.textContent).toBe(lines.join(""))

    for (const {now, ...identity} of VOTERS) {
        for (const value of Object.values(identity)) {
            expect(first).not.toContain(value)
        }
        expect(first).not.toContain(String(new Date(now).getUTCFullYear()))
    }
})
