/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {act, fireEvent, render, screen, waitFor, within} from "@testing-library/react"
import {CoreAdminContext, ShowBase, type DataProvider} from "react-admin"
import {SettingsContext} from "@/providers/SettingsContextProvider"
import {Publish} from "./Publish"
import {EPublishType} from "./EPublishType"

// The first render loads Material UI and react-admin's core: slow on a cold runner.
jest.setTimeout(15_000)

const mockUpdateElection = jest.fn()
const mockUpdateEvent = jest.fn()
const mockOpenSigning = jest.fn()

// React Router needs the encoders and fetch Request that jsdom lacks.
jest.mock("react-router-dom", () => {
    const {TextEncoder, TextDecoder} = jest.requireActual("node:util")
    const {Request} = jest.requireActual("cross-fetch")
    Object.assign(globalThis, {TextEncoder, TextDecoder, Request})
    return jest.requireActual("react-router-dom")
})
// The real react-admin core: the record, its refresh and its polling are what is under test.
jest.mock("react-admin", () => ({
    ...jest.requireActual("ra-core"),
    Button: ({label, children, ...props}: {label: string; children?: React.ReactNode}) =>
        require("react").createElement("button", props, label, children),
}))
jest.mock("@apollo/client", () => ({
    gql: (parts: TemplateStringsArray) => parts.join(""),
    useMutation: (query: string) => [
        query.includes("mutation UpdateElectionVotingStatus")
            ? mockUpdateElection
            : query.includes("mutation UpdateEventVotingStatus")
              ? mockUpdateEvent
              : jest.fn(),
        {},
    ],
    useQuery: () => ({data: undefined, loading: false}),
}))
jest.mock("react-i18next", () => ({
    useTranslation: () => ({t: (key: string) => key, i18n: {language: "en"}}),
}))
jest.mock("@/providers/TenantContextProvider", () => ({useTenantStore: () => ["tenant"]}))
jest.mock("@/providers/AuthContextProvider", () => ({
    AuthContext: require("react").createContext({
        isAuthorized: () => true,
        isGoldUser: () => true,
        reauthWithGold: () => undefined,
    }),
}))
jest.mock("@/providers/SettingsContextProvider", () => ({
    SettingsContext: require("react").createContext({globalSettings: {}}),
}))
jest.mock("@/lib/helpers", () => ({convertToNumber: () => undefined}))
jest.mock("@sequentech/ui-core", () => ({
    ...require("../../../../ui-core/src/types/CoreTypes"),
    ...require("../../../../ui-core/src/types/ElectionPresentation"),
    ...require("../../../../ui-core/src/types/ElectionEventPresentation"),
}))
jest.mock("@/gql/graphql", () => ({
    VotingStatusChannel: {
        Online: "ONLINE",
        Kiosk: "KIOSK",
        EarlyVoting: "EARLY_VOTING",
        Telephone: "TELEPHONE",
    },
}))
// The list itself is a react-admin List of publications; its toolbar holds the Stop button.
jest.mock("./PublishList", () => {
    const {PublishActions} = jest.requireActual("./PublishActions")
    const {EPublishActionsType} = jest.requireActual("./EPublishType")
    return {
        PublishList: (props: Record<string, unknown>) =>
            require("react").createElement(PublishActions, {
                ...props,
                type: EPublishActionsType.List,
            }),
    }
})
jest.mock("./usePublishPermissions", () => ({
    usePublishPermissions: () => ({canPublishStopVoting: true, canPublishStartVoting: true}),
}))
jest.mock("@/hooks/useZonedFormat", () => ({
    useEventPresentation: () => ({ballot_box_seal_policy: "do-not-seal"}),
}))
jest.mock(
    "@sequentech/ui-essentials",
    () => ({
        Dialog: ({
            open,
            handleClose,
            children,
        }: {
            open: boolean
            handleClose: (confirmed: boolean) => void
            children?: React.ReactNode
        }) =>
            open
                ? require("react").createElement(
                      "div",
                      {role: "dialog"},
                      children,
                      require("react").createElement(
                          "button",
                          {onClick: () => handleClose(true)},
                          "Confirm"
                      )
                  )
                : null,
    }),
    {virtual: true}
)
jest.mock("./PublishExport", () => ({__esModule: true, default: () => null}))
jest.mock("./PublishGenerate", () => ({PublishGenerate: () => null}))
jest.mock("./EditPreview", () => ({EditPreview: () => null}))
jest.mock("./FiredTransitions", () => ({FiredTransitions: () => null}))
jest.mock("./SkippedElectionsAlert", () => ({SkippedElectionsAlert: () => null}))
jest.mock("./InitializationCountryDialog", () => ({InitializationCountryDialog: () => null}))
jest.mock("@/resources/ElectionEvent/Signatures/WaitingForThisPost", () => ({
    WaitingForThisPost: () => null,
}))
jest.mock("@/hooks/useSignedAction", () => ({
    useSignedAction: () => mockOpenSigning,
    useOptionalSigningRequest: () => null,
}))
jest.mock("@/components/FormDialog", () => ({__esModule: true, default: () => null}))

// What the server holds: Stop changes it, at once or once the last signature is in.
let server: {election: string; event: string}

const dataProvider = {
    getOne: async (resource: string, {id}: {id: string}) => ({
        data: {
            id,
            election_event_id: "event",
            status: {
                voting_status:
                    resource === "sequent_backend_election" ? server.election : server.event,
            },
            voting_channels: {online: true},
            presentation: {},
        },
    }),
    getList: async () => ({data: [], total: 0}),
    getMany: async () => ({data: []}),
    getManyReference: async () => ({data: [], total: 0}),
} as unknown as DataProvider

const showTab = (type: EPublishType.Election | EPublishType.Event, pollMs: number) => {
    const onElection = type === EPublishType.Election
    render(
        <CoreAdminContext dataProvider={dataProvider}>
            <SettingsContext.Provider
                value={
                    {
                        globalSettings: {
                            QUERY_POLL_INTERVAL_MS: pollMs,
                            QUERY_FAST_POLL_INTERVAL_MS: pollMs,
                        },
                    } as React.ContextType<typeof SettingsContext>
                }
            >
                <ShowBase
                    resource={
                        onElection ? "sequent_backend_election" : "sequent_backend_election_event"
                    }
                    id={onElection ? "election" : "event"}
                >
                    <Publish
                        electionEventId="event"
                        electionId={onElection ? "election" : undefined}
                        type={type}
                    />
                </ShowBase>
            </SettingsContext.Provider>
        </CoreAdminContext>
    )
}

const stopButton = () =>
    screen.getByRole("button", {name: "publish.action.stopVotingPeriod"}) as HTMLButtonElement

const stopOnlineVoting = async () => {
    await waitFor(() => expect(stopButton().disabled).toBe(false), {timeout: 5000})
    fireEvent.click(stopButton())
    fireEvent.click(within(screen.getByRole("menu")).getByText("publish.action.stopOnlineVoting"))
    await act(async () => fireEvent.click(screen.getByRole("button", {name: "Confirm"})))
}

const startButton = () =>
    screen.getByRole("button", {name: "publish.action.startVotingPeriod"}) as HTMLButtonElement

const startOnlineVoting = async () => {
    await waitFor(() => expect(startButton().disabled).toBe(false), {timeout: 5000})
    fireEvent.click(startButton())
    fireEvent.click(within(screen.getByRole("menu")).getByText("publish.action.startOnlineVoting"))
    await act(async () => fireEvent.click(screen.getByRole("button", {name: "Confirm"})))
}

// Long enough that only an explicit refresh can show the change within a test.
const NO_POLL_MS = 600_000

beforeEach(() => {
    jest.clearAllMocks()
    server = {election: "OPEN", event: "OPEN"}
    mockOpenSigning.mockImplementation(
        (reply?: {signing_request?: {id: string} | null}) => !!reply?.signing_request
    )
    mockUpdateElection.mockImplementation(async () => {
        server.election = "CLOSED"
        return {data: {update_election_voting_status: {election_id: "election"}}}
    })
    mockUpdateEvent.mockImplementation(async () => {
        server.event = "CLOSED"
        return {
            data: {update_event_voting_status: {election_event_id: "event", skipped_elections: []}},
        }
    })
})

describe("the Publish tab after Stop", () => {
    it("disables Stop on the election's tab as soon as the stop applies", async () => {
        showTab(EPublishType.Election, NO_POLL_MS)
        await stopOnlineVoting()

        expect(mockUpdateElection).toHaveBeenCalledWith({
            variables: {
                votingStatus: "CLOSED",
                electionId: "election",
                electionEventId: "event",
                votingChannel: ["ONLINE"],
            },
        })
        await waitFor(() => expect(stopButton().disabled).toBe(true))
        expect(screen.queryByRole("progressbar")).toBeNull()
    })

    it("disables Stop on the event's tab as soon as the stop applies", async () => {
        showTab(EPublishType.Event, NO_POLL_MS)
        await stopOnlineVoting()

        expect(mockUpdateEvent).toHaveBeenCalledTimes(1)
        await waitFor(() => expect(stopButton().disabled).toBe(true))
        expect(screen.queryByRole("progressbar")).toBeNull()
    })

    it("disables Stop on the election's tab once the signatures are in, with the signing panel closed", async () => {
        mockUpdateElection.mockResolvedValue({
            data: {
                update_election_voting_status: {
                    election_id: "election",
                    signing_request: {id: "request"},
                },
            },
        })
        showTab(EPublishType.Election, 50)
        await stopOnlineVoting()

        expect(mockOpenSigning).toHaveBeenCalledTimes(1)
        // Waiting for signatures: nothing has stopped yet.
        await waitFor(() => expect(stopButton().disabled).toBe(false))
        expect(screen.queryByRole("progressbar")).toBeNull()

        // The last signer signs elsewhere and the stop runs; the panel's
        // onChange never fires here.
        server.election = "CLOSED"
        await waitFor(() => expect(stopButton().disabled).toBe(true), {timeout: 2000})
    })
})

describe("the Publish tab's event Start", () => {
    it("opens one signing request for the event and changes nothing yet", async () => {
        server = {election: "PAUSED", event: "PAUSED"}
        mockUpdateEvent.mockResolvedValue({
            data: {
                update_event_voting_status: {
                    election_event_id: "event",
                    skipped_elections: [],
                    signing_request: {id: "request"},
                },
            },
        })
        showTab(EPublishType.Event, NO_POLL_MS)
        await startOnlineVoting()

        expect(mockUpdateEvent).toHaveBeenCalledTimes(1)
        expect(mockUpdateEvent).toHaveBeenCalledWith({
            variables: {
                electionEventId: "event",
                votingStatus: "OPEN",
                votingChannel: ["ONLINE"],
            },
        })
        expect(mockOpenSigning).toHaveBeenCalledTimes(1)
        expect(mockOpenSigning.mock.calls[0][0]).toEqual(
            expect.objectContaining({signing_request: {id: "request"}})
        )
        // Waiting for signatures: voting hasn't started, so Start stays available.
        await waitFor(() => expect(startButton().disabled).toBe(false))
        expect(screen.queryByRole("progressbar")).toBeNull()
    })

    it("starts the event's voting at once when it needs no signatures", async () => {
        server = {election: "PAUSED", event: "PAUSED"}
        mockUpdateEvent.mockImplementation(async () => {
            server.event = "OPEN"
            return {
                data: {
                    update_event_voting_status: {election_event_id: "event", skipped_elections: []},
                },
            }
        })
        showTab(EPublishType.Event, NO_POLL_MS)
        await startOnlineVoting()

        expect(mockUpdateEvent).toHaveBeenCalledTimes(1)
        expect(mockOpenSigning).toHaveBeenCalledTimes(1)
        await waitFor(() => expect(startButton().disabled).toBe(true))
    })
})
