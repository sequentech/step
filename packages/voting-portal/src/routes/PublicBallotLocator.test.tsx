// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {act, render, screen, waitFor} from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import {ThemeProvider} from "@mui/material/styles"
import {EPublicBallotLookupPolicy, IElectionEventPresentation} from "@sequentech/ui-core"
import theme from "../../../ui-essentials/src/services/theme"
import {ElectionEventConfigDocument} from "../services/ElectionEventConfig"
import PublicBallotLocator from "./PublicBallotLocator"

jest.mock("react-i18next", () => ({
    useTranslation: () => ({
        t: (key: string, values?: {ballotId?: string}) =>
            values?.ballotId ? `${key} ${values.ballotId}` : key,
        i18n: {language: "en"},
    }),
}))
jest.mock(
    "@sequentech/ui-essentials",
    () => ({
        PageLimit: jest.requireActual("../../../ui-essentials/src/components/PageLimit/PageLimit")
            .default,
    }),
    {virtual: true}
)
jest.mock("../providers/SettingsContextProvider", () => {
    const settings = {globalSettings: {HASURA_URL: "http://hasura.example/v1/graphql"}}
    return {SettingsContext: require("react").createContext(settings)}
})

const BALLOT_ID = "0123456789abcdef".repeat(4)
const OTHER_BALLOT_ID = "fedcba9876543210".repeat(4)
const PATH = "/tenant/tenant-1/event/event-1/election/election-1/public-ballot-locator"

const fetchMock = jest.fn()
const originalFetch = global.fetch

const eventConfig = (
    presentation: Partial<IElectionEventPresentation>
): ElectionEventConfigDocument => ({
    id: "config-1",
    tenant_id: "tenant-1",
    election_event_id: "event-1",
    election_event_presentation: presentation as IElectionEventPresentation,
})

const ENABLED = eventConfig({public_ballot_lookup_policy: EPublicBallotLookupPolicy.ENABLED})

const respond = (status: number, body?: unknown) =>
    fetchMock.mockResolvedValue({
        ok: status >= 200 && status < 300,
        status,
        json: () => Promise.resolve(body),
    })

const answer = (ballotStatus: string) =>
    respond(200, {data: {public_locate_ballot: {status: ballotStatus}}})

const refuse = (code: string) => respond(200, {errors: [{message: "refused", extensions: {code}}]})

const renderPage = (hash = "", config: ElectionEventConfigDocument | undefined = ENABLED) =>
    renderWith({hash, config})

const renderWith = ({
    hash,
    config,
    onRetry = () => {},
}: {
    hash: string
    config: ElectionEventConfigDocument | undefined
    onRetry?: () => void
}) => {
    window.history.replaceState(null, "", `${PATH}${hash}`)
    return render(
        <ThemeProvider theme={theme}>
            <PublicBallotLocator
                tenantId="tenant-1"
                eventId="event-1"
                electionId="election-1"
                eventConfig={config}
                onRetry={onRetry}
            />
        </ThemeProvider>
    )
}

const followPageLink = async (hash: string) => {
    await act(async () => {
        const changed = new Promise((resolve) =>
            window.addEventListener("hashchange", resolve, {once: true})
        )
        window.location.hash = hash
        await changed
    })
}

beforeEach(() => {
    fetchMock.mockReset()
    global.fetch = fetchMock
})

afterAll(() => {
    global.fetch = originalFetch
})

describe("PublicBallotLocator", () => {
    it.each([
        [
            "the policy is disabled",
            {public_ballot_lookup_policy: EPublicBallotLookupPolicy.DISABLED},
        ],
        ["the policy is missing", {}],
    ])("says the check is not available and sends nothing when %s", (_name, presentation) => {
        renderPage(`#${BALLOT_ID}`, eventConfig(presentation))

        expect(screen.getByText("publicBallotLocator.unavailable")).toBeInTheDocument()
        expect(screen.queryByRole("textbox")).toBeNull()
        expect(fetchMock).not.toHaveBeenCalled()
    })

    it("offers to try again when the event config could not be loaded", async () => {
        const user = userEvent.setup()
        const onRetry = jest.fn()
        renderWith({hash: `#${BALLOT_ID}`, config: undefined, onRetry})

        expect(screen.getByText("publicBallotLocator.loadError")).toBeInTheDocument()
        expect(screen.queryByText("publicBallotLocator.unavailable")).toBeNull()
        expect(screen.queryByRole("textbox")).toBeNull()
        expect(fetchMock).not.toHaveBeenCalled()

        await user.click(screen.getByRole("button", {name: "publicBallotLocator.retry"}))
        expect(onRetry).toHaveBeenCalledTimes(1)
    })

    it.each([
        ["the visitor's language", {en: {name: "Board election"}, es: {name: "Elección"}}],
        ["the event's default language", {es: {name: "Board election"}}],
    ])("names the election event in %s", (_name, i18n) => {
        renderPage(
            "",
            eventConfig({
                i18n,
                language_conf: {default_language_code: "es"},
                public_ballot_lookup_policy: EPublicBallotLookupPolicy.ENABLED,
            })
        )

        expect(screen.getByText("Board election")).toBeInTheDocument()
    })

    it("checks the Ballot ID in the fragment without credentials", async () => {
        answer("found")
        renderPage(`#${BALLOT_ID.toUpperCase()}`)

        expect(
            await screen.findByText(`publicBallotLocator.found ${BALLOT_ID}`)
        ).toBeInTheDocument()
        expect(fetchMock).toHaveBeenCalledTimes(1)
        const [url, init] = fetchMock.mock.calls[0]
        expect(url).toBe("http://hasura.example/v1/graphql")
        expect(init.credentials).toBe("omit")
        expect(init).not.toHaveProperty("headers")
        expect(JSON.parse(init.body).variables).toEqual({
            tenant_id: "tenant-1",
            election_event_id: "event-1",
            election_id: "election-1",
            ballot_id: BALLOT_ID,
        })
    })

    it("explains why a ballot may not be found", async () => {
        answer("not-found")
        const {container} = renderPage(`#${BALLOT_ID}`)

        expect(
            await screen.findByText(`publicBallotLocator.notFound ${BALLOT_ID}`)
        ).toBeInTheDocument()
        expect(screen.getByText("publicBallotLocator.notFoundReasons")).toBeInTheDocument()
        expect(screen.getByText("publicBallotLocator.notFoundOtherElection")).toBeInTheDocument()
        expect(container.querySelector(".public-ballot-locator-failure")).not.toBeNull()
    })

    it.each([
        ["a rate limit", () => respond(429)],
        ["a server error", () => respond(500)],
        ["a busy server", () => refuse("busy")],
        ["an unknown status", () => answer("in-the-tally")],
        ["a network error", () => fetchMock.mockRejectedValue(new TypeError("offline"))],
    ])("asks to try later after %s", async (_name, arrange) => {
        arrange()
        renderPage(`#${BALLOT_ID}`)

        expect(await screen.findByText("publicBallotLocator.error")).toBeInTheDocument()
    })

    it.each([
        ["the link is damaged", "invalid-request", "publicBallotLocator.invalidLink"],
        [
            "the check was turned off after the ballots were published",
            "not-offered",
            "publicBallotLocator.unavailable",
        ],
    ])("doesn't ask to try later when %s", async (_name, code, text) => {
        refuse(code)
        renderPage(`#${BALLOT_ID}`)

        expect(await screen.findByText(text)).toBeInTheDocument()
        expect(screen.queryByText("publicBallotLocator.error")).toBeNull()
    })

    it("shows the input and checks nothing without a fragment", () => {
        renderPage()

        expect(screen.getByRole("textbox")).toHaveValue("")
        expect(screen.getByText("publicBallotLocator.note")).toBeInTheDocument()
        expect(fetchMock).not.toHaveBeenCalled()
    })

    it("rejects a fragment that is not a whole Ballot ID", () => {
        renderPage("#abcd")

        expect(screen.getByRole("alert")).toHaveTextContent("publicBallotLocator.invalidBallotId")
        expect(fetchMock).not.toHaveBeenCalled()
    })

    it("keeps the result and the input when a page link changes the fragment", async () => {
        answer("found")
        renderPage(`#${BALLOT_ID}`)
        await screen.findByText(`publicBallotLocator.found ${BALLOT_ID}`)

        await followPageLink("#main-content")

        expect(screen.getByRole("alert")).toHaveTextContent("")
        expect(screen.getByRole("textbox")).toHaveValue(BALLOT_ID)
        expect(screen.getByText(`publicBallotLocator.found ${BALLOT_ID}`)).toBeInTheDocument()
        expect(fetchMock).toHaveBeenCalledTimes(1)
    })

    it("still checks a Ballot ID typed after a page link changed the fragment", async () => {
        answer("found")
        const user = userEvent.setup()
        renderPage()
        await followPageLink("#main-content")
        expect(screen.getByRole("alert")).toHaveTextContent("")
        expect(screen.getByRole("textbox")).toHaveValue("")

        await user.type(screen.getByRole("textbox"), OTHER_BALLOT_ID)
        await user.click(screen.getByRole("button", {name: "publicBallotLocator.check"}))

        expect(
            await screen.findByText(`publicBallotLocator.found ${OTHER_BALLOT_ID}`)
        ).toBeInTheDocument()
        expect(window.location.hash).toBe(`#${OTHER_BALLOT_ID}`)
    })

    it.each([
        ["a telephone prefix", "abcd"],
        ["a short ID", BALLOT_ID.slice(2)],
        ["non-hex characters", `${BALLOT_ID.slice(1)}z`],
    ])("rejects %s typed in the input", async (_name, typed) => {
        const user = userEvent.setup()
        renderPage()

        await user.type(screen.getByRole("textbox"), typed)
        await user.click(screen.getByRole("button", {name: "publicBallotLocator.check"}))

        expect(screen.getByRole("alert")).toHaveTextContent("publicBallotLocator.invalidBallotId")
        expect(fetchMock).not.toHaveBeenCalled()
    })

    it("puts a typed Ballot ID in the fragment and checks it", async () => {
        answer("not-found")
        const user = userEvent.setup()
        renderPage(`#${BALLOT_ID}`)
        await screen.findByText(`publicBallotLocator.notFound ${BALLOT_ID}`)
        const historyLength = window.history.length

        answer("found")
        const input = screen.getByRole("textbox")
        await user.clear(input)
        await user.type(input, `  ${OTHER_BALLOT_ID}  `)
        await user.click(screen.getByRole("button", {name: "publicBallotLocator.check"}))

        expect(
            await screen.findByText(`publicBallotLocator.found ${OTHER_BALLOT_ID}`)
        ).toBeInTheDocument()
        expect(window.location.pathname).toBe(PATH)
        expect(window.location.search).toBe("")
        expect(window.location.hash).toBe(`#${OTHER_BALLOT_ID}`)
        expect(window.history).toHaveLength(historyLength)
        expect(fetchMock).toHaveBeenCalledTimes(2)
        expect(JSON.parse(fetchMock.mock.calls[1][1].body).variables.ballot_id).toBe(
            OTHER_BALLOT_ID
        )
    })

    it("checks the same Ballot ID again on request", async () => {
        answer("not-found")
        const user = userEvent.setup()
        renderPage(`#${BALLOT_ID}`)
        await screen.findByText(`publicBallotLocator.notFound ${BALLOT_ID}`)

        await user.click(screen.getByRole("button", {name: "publicBallotLocator.check"}))

        await waitFor(() => expect(fetchMock).toHaveBeenCalledTimes(2))
    })
})
