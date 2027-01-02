/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {act, fireEvent, render, screen, waitFor} from "@testing-library/react"
import CreateEvent, {EventProcessors, isTooSoonToSign, warningParams} from "./CreateScheduledEvent"
import {adminDateTimeFormat} from "@/components/timezones/timeZoneService"

jest.mock("@sequentech/ui-core", () => ({
    ...jest.requireActual("../../../../ui-core/src/types/VotingChannel"),
    ...jest.requireActual("../../../../ui-core/src/services/timeZones"),
    ...jest.requireActual("../../../../ui-core/src/services/eventTimeZones"),
    ...jest.requireActual("../../../../ui-core/src/types/ScheduledOutcome"),
    ...jest.requireActual("../../../../ui-core/src/types/ElectionEventPresentation"),
}))
const mockSave = jest.fn().mockResolvedValue({data: {manage_election_dates: {}}})
const mockNotify = jest.fn()
const mockRefetch = jest.fn()
const mockSetValue = jest.fn()
jest.mock("react-hook-form", () => ({useFormContext: () => ({setValue: mockSetValue})}))
const mockT = (key: string, options?: {action?: unknown}) =>
    typeof options?.action === "string" ? `${key}(${options.action})` : key
let mockEvent: Record<string, unknown> | undefined
let mockElectionEvent: Record<string, unknown> | undefined
jest.mock("@apollo/client", () => ({
    gql: (s: TemplateStringsArray) => s.join(""),
    useMutation: () => [mockSave],
    useQuery: () => ({data: undefined}),
}))
jest.mock("react-i18next", () => ({useTranslation: () => ({t: mockT, i18n: {language: "en"}})}))
jest.mock("@/hooks/useAliasRenderer", () => ({useAliasRenderer: () => () => "El1"}))
jest.mock("@/providers/TenantContextProvider", () => ({useTenantStore: () => ["tenant"]}))
let mockIsGold = true
const mockReauthWithGold = jest.fn().mockResolvedValue(undefined)
jest.mock("@/providers/AuthContextProvider", () => ({
    AuthContext: require("react").createContext({
        isGoldUser: () => mockIsGold,
        reauthWithGold: (redirectUri: string) => mockReauthWithGold(redirectUri),
    }),
}))
const mockSelectElection = jest.fn()
jest.mock("@/components/election/SelectElection", () => ({
    __esModule: true,
    default: (props: unknown) => {
        mockSelectElection(props)
        return null
    },
}))
jest.mock("react-admin", () => ({
    Create: ({children}: React.PropsWithChildren) => children,
    SimpleForm: ({
        children,
        onSubmit,
        toolbar,
    }: React.PropsWithChildren<{onSubmit: () => void; toolbar?: React.ReactNode}>) =>
        require("react").createElement(
            "form",
            {
                onSubmit: (e: React.FormEvent) => {
                    e.preventDefault()
                    onSubmit()
                },
            },
            children,
            toolbar ?? require("react").createElement("button", {type: "submit"}, "Save")
        ),
    Toolbar: ({children}: React.PropsWithChildren) => children,
    SaveButton: ({disabled}: {disabled?: boolean}) =>
        require("react").createElement("button", {type: "submit", disabled}, "Save"),
    useGetOne: (resource: string) => ({
        data:
            resource === "sequent_backend_scheduled_event"
                ? mockEvent
                : resource === "sequent_backend_election_event"
                  ? mockElectionEvent
                  : undefined,
        refetch: mockRefetch,
    }),
    useGetList: () => ({data: []}),
    useNotify: () => mockNotify,
    useRefresh: () => jest.fn(),
}))
const props = {electionEventId: "event", setIsOpenDrawer: jest.fn(), getElectionName: () => "El1"}
beforeEach(() => {
    mockEvent = undefined
    mockElectionEvent = undefined
    mockIsGold = true
    mockReauthWithGold.mockClear()
    mockSave.mockClear()
    mockNotify.mockClear()
    mockSelectElection.mockClear()
})
/** The scheduled time, entered as a wall time in the row's zone (UTC: nothing is configured). */
const enterTime = (local = "2027-01-01T12:00") =>
    fireEvent.change(screen.getByLabelText(/lifecycle.input.scheduledAt/), {target: {value: local}})
const checkbox = (channel: string) =>
    screen.getByRole("checkbox", {name: `common.channel.${channel}`}) as HTMLInputElement

it("schedules only the event-wide end from the lockdown banner and shows a server refusal", async () => {
    render(
        React.createElement(CreateEvent, {
            ...props,
            fixedProcessor: EventProcessors.END_LOCKDOWN_PERIOD,
        })
    )
    expect(screen.queryAllByRole("checkbox")).toHaveLength(0)
    const type = screen.getByRole("combobox", {name: "eventsScreen.eventType.label"})
    expect(type.getAttribute("aria-disabled")).toBe("true")
    enterTime()
    const error = "Cannot change an ambiguous or invalid lockdown schedule."
    mockSave.mockResolvedValueOnce({data: {manage_election_dates: {error_msg: error}}})
    fireEvent.click(screen.getByText("Save"))
    await waitFor(() => expect(mockNotify).toHaveBeenCalledWith(error, {type: "error"}))
    expect(mockSave).toHaveBeenCalledWith({
        variables: expect.objectContaining({
            electionEventId: "event",
            electionId: null,
            eventProcessor: "END_LOCKDOWN_PERIOD",
        }),
    })
})

it("schedules an event-wide start of lockdown from Add and shows a server refusal", async () => {
    render(React.createElement(CreateEvent, props))
    const select = screen.getByRole("combobox", {name: "eventsScreen.eventType.label"})
    fireEvent.mouseDown(select)
    const option = "eventsScreen.eventType.START_LOCKDOWN_PERIOD"
    mockSelectElection.mockClear()
    fireEvent.click(await screen.findByRole("option", {name: option}))
    // Lockdown is the whole event's: there is no election to choose.
    expect(mockSelectElection).not.toHaveBeenCalled()
    expect(screen.queryAllByRole("checkbox")).toHaveLength(0)
    enterTime()
    const error = "Choose a future date for the lockdown schedule."
    mockSave.mockResolvedValueOnce({data: {manage_election_dates: {error_msg: error}}})
    fireEvent.click(screen.getByText("Save"))
    await waitFor(() => expect(mockNotify).toHaveBeenCalledWith(error, {type: "error"}))
    expect(mockSave).toHaveBeenCalledWith({
        variables: expect.objectContaining({
            electionEventId: "event",
            electionId: null,
            eventProcessor: EventProcessors.START_LOCKDOWN_PERIOD,
        }),
    })
})

const EVENT_WIDE_WHEN_UNCHOSEN = [
    EventProcessors.ALLOW_INIT_REPORT,
    EventProcessors.ALLOW_VOTING_PERIOD_END,
    EventProcessors.ALLOW_TALLY,
    EventProcessors.START_READINESS_TEST,
    EventProcessors.END_FINAL_TESTING,
    EventProcessors.START_TEST_VOTING,
]
it.each(EVENT_WIDE_WHEN_UNCHOSEN)("applies %s to all elections if none is chosen", async (type) => {
    render(React.createElement(CreateEvent, props))
    const select = screen.getByRole("combobox", {name: "eventsScreen.eventType.label"})
    fireEvent.mouseDown(select)
    const option = await screen.findByRole("option", {name: `eventsScreen.eventType.${type}`})
    fireEvent.click(option)
    expect(mockSelectElection).toHaveBeenLastCalledWith(
        expect.objectContaining({isRequired: false, value: null})
    )
    enterTime()
    fireEvent.click(screen.getByText("Save"))
    const variables = expect.objectContaining({electionId: null, eventProcessor: type})
    await waitFor(() => expect(mockSave).toHaveBeenCalledWith({variables}))
})

it("keeps a chosen election's schedule scoped to that election", async () => {
    render(React.createElement(CreateEvent, props))
    const select = screen.getByRole("combobox", {name: "eventsScreen.eventType.label"})
    fireEvent.mouseDown(select)
    const option = "eventsScreen.eventType.START_TEST_VOTING"
    fireEvent.click(await screen.findByRole("option", {name: option}))
    const [selectProps] = mockSelectElection.mock.calls.slice(-1)[0]
    act(() => selectProps.onSelectElection("election-1"))
    expect(mockSelectElection).toHaveBeenLastCalledWith(
        expect.objectContaining({isRequired: false, value: "election-1"})
    )
    enterTime()
    fireEvent.click(screen.getByText("Save"))
    const variables = expect.objectContaining({
        electionId: "election-1",
        eventProcessor: EventProcessors.START_TEST_VOTING,
    })
    await waitFor(() => expect(mockSave).toHaveBeenCalledWith({variables}))
})

it("shows a voting transition's refusal as the server gives it and leaves the editor open", async () => {
    const setIsOpenDrawer = jest.fn()
    render(React.createElement(CreateEvent, {...props, setIsOpenDrawer}))
    enterTime()
    mockSave.mockResolvedValueOnce({
        data: {manage_election_dates: {error_msg: "Synthetic schedule conflict"}},
    })
    fireEvent.click(screen.getByText("Save"))
    await waitFor(() =>
        expect(mockNotify).toHaveBeenCalledWith("Synthetic schedule conflict", {
            type: "error",
        })
    )
    expect(setIsOpenDrawer).not.toHaveBeenCalled()
    expect((screen.getByText("Save") as HTMLButtonElement).disabled).toBe(false)
})

it("offers all four channels and submits online + kiosk by default", async () => {
    render(React.createElement(CreateEvent, props))
    expect(screen.getAllByRole("checkbox")).toHaveLength(4)
    expect(checkbox("online").checked).toBe(true)
    expect(checkbox("kiosk").checked).toBe(true)
    enterTime()
    fireEvent.click(screen.getByText("Save"))
    await waitFor(() =>
        expect(mockSave).toHaveBeenCalledWith({
            variables: expect.objectContaining({votingChannels: ["ONLINE", "KIOSK"]}),
        })
    )
})
it("allows any channel combination but prevents clearing the final channel", async () => {
    render(React.createElement(CreateEvent, props))
    fireEvent.click(checkbox("telephone"))
    fireEvent.click(checkbox("online"))
    fireEvent.click(checkbox("kiosk"))
    expect(checkbox("telephone").disabled).toBe(true)
    expect(mockSetValue).toHaveBeenLastCalledWith("event_payload.voting_channels", ["TELEPHONE"], {
        shouldDirty: true,
    })
    enterTime()
    fireEvent.click(screen.getByText("Save"))
    await waitFor(() =>
        expect(mockSave).toHaveBeenCalledWith({
            variables: expect.objectContaining({votingChannels: ["TELEPHONE"]}),
        })
    )
})
it.each([undefined, null, []])(
    "loads legacy end schedules with default channels (%s)",
    async (channels) => {
        mockEvent = {
            event_processor: "END_VOTING_PERIOD",
            event_payload: {election_id: "election", voting_channels: channels},
            cron_config: {scheduled_date: "2027-01-01T12:00:00Z"},
        }
        render(
            React.createElement(CreateEvent, {
                ...props,
                isEditEvent: true,
                selectedEventId: "schedule",
            })
        )
        fireEvent.click(screen.getByText("Save"))
        await waitFor(() =>
            expect(mockSave).toHaveBeenCalledWith({
                variables: expect.objectContaining({
                    eventProcessor: "END_VOTING_PERIOD",
                    votingChannels: ["ONLINE", "KIOSK"],
                }),
            })
        )
    }
)
it("loads and preserves explicit channels when the edit record arrives asynchronously", async () => {
    const view = render(
        React.createElement(CreateEvent, {...props, isEditEvent: true, selectedEventId: "schedule"})
    )
    mockEvent = {
        event_processor: "END_VOTING_PERIOD",
        event_payload: {voting_channels: ["EARLY_VOTING", "TELEPHONE"]},
        cron_config: {scheduled_date: "2027-01-01T12:00:00Z"},
    }
    view.rerender(
        React.createElement(CreateEvent, {...props, isEditEvent: true, selectedEventId: "schedule"})
    )
    expect(checkbox("online").checked).toBe(false)
    expect(checkbox("early_voting").checked).toBe(true)
    fireEvent.click(screen.getByText("Save"))
    await waitFor(() =>
        expect(mockSave).toHaveBeenCalledWith({
            variables: expect.objectContaining({votingChannels: ["EARLY_VOTING", "TELEPHONE"]}),
        })
    )
})

it("blocks a start schedule that opens online and early voting together", async () => {
    render(React.createElement(CreateEvent, props))
    enterTime()
    fireEvent.click(checkbox("early_voting"))
    expect(screen.getByText("eventsScreen.messages.onlineWithEarlyVoting")).toBeTruthy()
    const save = screen.getByText("Save") as HTMLButtonElement
    expect(save.disabled).toBe(true)
    fireEvent.submit(save.closest("form") as HTMLFormElement)
    await waitFor(() => expect(mockSave).not.toHaveBeenCalled())

    fireEvent.click(checkbox("online"))
    expect(screen.queryByText("eventsScreen.messages.onlineWithEarlyVoting")).toBeNull()
    expect(save.disabled).toBe(false)
})
it("lets an end schedule close online and early voting together", async () => {
    mockEvent = {
        event_processor: "END_VOTING_PERIOD",
        event_payload: {election_id: "election", voting_channels: ["ONLINE", "EARLY_VOTING"]},
        cron_config: {scheduled_date: "2027-01-01T12:00:00Z"},
    }
    render(
        React.createElement(CreateEvent, {...props, isEditEvent: true, selectedEventId: "schedule"})
    )
    expect(screen.queryByText("eventsScreen.messages.onlineWithEarlyVoting")).toBeNull()
    fireEvent.click(screen.getByText("Save"))
    await waitFor(() =>
        expect(mockSave).toHaveBeenCalledWith({
            variables: expect.objectContaining({votingChannels: ["ONLINE", "EARLY_VOTING"]}),
        })
    )
})
it("shows the reason when the API rejects a schedule and lets the admin retry", async () => {
    const reason = "A start voting period schedule cannot open ONLINE and EARLY_VOTING together."
    mockSave.mockRejectedValueOnce({graphQLErrors: [{message: reason}]})
    render(React.createElement(CreateEvent, props))
    enterTime()
    fireEvent.click(screen.getByText("Save"))
    await waitFor(() => expect(mockNotify).toHaveBeenCalledWith(reason, {type: "error"}))
    expect(checkbox("kiosk").disabled).toBe(false)
})

it("saves the wall time and zone with the instant", async () => {
    render(React.createElement(CreateEvent, props))
    enterTime("2028-04-09T00:00")
    fireEvent.click(screen.getByText("Save"))
    // Nothing configured: the row's zone is UTC (design §2 migration default).
    await waitFor(() =>
        expect(mockSave).toHaveBeenCalledWith({
            variables: expect.objectContaining({
                scheduledDate: "2028-04-09T00:00:00Z",
                localDateTime: "2028-04-09T00:00",
                timeZone: "UTC",
            }),
        })
    )
})
it("doesn't save without a scheduled time", async () => {
    render(React.createElement(CreateEvent, props))
    const save = screen.getByText("Save") as HTMLButtonElement
    expect(save.disabled).toBe(true)
    fireEvent.submit(save.closest("form") as HTMLFormElement)
    await waitFor(() => expect(mockSave).not.toHaveBeenCalled())
})
it("keeps an edited row's time as entered, in its own zone", async () => {
    mockElectionEvent = {
        presentation: {timezones: {configured: ["UTC", "Asia/Dubai"], primary: "UTC"}},
    }
    mockEvent = {
        event_processor: "START_VOTING_PERIOD",
        event_payload: {election_id: "election", voting_channels: ["ONLINE"]},
        cron_config: {
            scheduled_date: "2028-04-08T20:00:00Z",
            local: "2028-04-09T00:00",
            timezone: "Asia/Dubai",
        },
    }
    render(
        React.createElement(CreateEvent, {...props, isEditEvent: true, selectedEventId: "schedule"})
    )
    fireEvent.click(screen.getByText("Save"))
    await waitFor(() =>
        expect(mockSave).toHaveBeenCalledWith({
            variables: expect.objectContaining({
                scheduledDate: "2028-04-08T20:00:00Z",
                localDateTime: "2028-04-09T00:00",
                timeZone: "Asia/Dubai",
            }),
        })
    )
})
it("reports the save's warnings without blocking it", async () => {
    mockSave.mockResolvedValueOnce({
        data: {
            manage_election_dates: {
                warnings: [{code: "thirty-day", message_key: "lifecycle.warning.thirtyDay"}],
            },
        },
    })
    render(React.createElement(CreateEvent, props))
    enterTime()
    fireEvent.click(screen.getByText("Save"))
    await waitFor(() =>
        expect(mockNotify).toHaveBeenCalledWith(
            "eventsScreen.messages.createSuccess lifecycle.warning.thirtyDay",
            {type: "warning", multiLine: true}
        )
    )
})

it("saves a signed opening in the past and then warns to use the signed action (meta#15875)", async () => {
    mockSave.mockResolvedValueOnce({
        data: {
            manage_election_dates: {
                scheduled_date: "2026-11-20T09:00:00Z",
                warnings: [
                    {
                        code: "signed-transition-too-soon",
                        message_key: "lifecycle.input.pastVotingTime",
                        params: {minutes: 10, action_key: "signing.actions.open-voting.label"},
                    },
                ],
            },
        },
    })
    render(React.createElement(CreateEvent, props))
    enterTime("2026-11-20T09:00")
    fireEvent.click(screen.getByText("Save"))
    await waitFor(() =>
        expect(mockNotify).toHaveBeenCalledWith(
            "eventsScreen.messages.createSuccess lifecycle.input.pastVotingTime(signing.actions.open-voting.label)",
            {type: "warning", multiLine: true}
        )
    )
    expect(mockSave).toHaveBeenCalledTimes(1)
    expect(props.setIsOpenDrawer).toHaveBeenCalledWith(false)
})

it("saves an untouched row's time exactly as stored, seconds included", async () => {
    mockEvent = {
        event_processor: "END_VOTING_PERIOD",
        event_payload: {election_id: null, voting_channels: ["ONLINE"]},
        cron_config: {scheduled_date: "2027-01-01T12:00:30Z"},
    }
    render(
        React.createElement(CreateEvent, {...props, isEditEvent: true, selectedEventId: "schedule"})
    )
    fireEvent.click(checkbox("kiosk"))
    fireEvent.click(screen.getByText("Save"))
    await waitFor(() =>
        expect(mockSave).toHaveBeenCalledWith({
            variables: expect.objectContaining({
                scheduledDate: "2027-01-01T12:00:30Z",
                localDateTime: null,
                timeZone: null,
            }),
        })
    )
})
it("refuses a zone the event doesn't configure", async () => {
    mockEvent = {
        event_processor: "START_VOTING_PERIOD",
        event_payload: {election_id: "election", voting_channels: ["ONLINE"]},
        cron_config: {
            scheduled_date: "2028-04-08T20:00:00Z",
            local: "2028-04-09T00:00",
            timezone: "Asia/Dubai",
        },
    }
    render(
        React.createElement(CreateEvent, {...props, isEditEvent: true, selectedEventId: "schedule"})
    )
    expect(screen.getByText("lifecycle.input.unconfiguredZone")).toBeTruthy()
    const save = screen.getByText("Save") as HTMLButtonElement
    expect(save.disabled).toBe(true)
    fireEvent.submit(save.closest("form") as HTMLFormElement)
    await waitFor(() => expect(mockSave).not.toHaveBeenCalled())
})
it("words a warning's wall times, zone and election", () => {
    const zones = jest.requireActual("../../../../ui-core/src/services/timeZones")
    const text = {
        t: ((key: string, options?: {defaultValue?: string}) =>
            options?.defaultValue ?? key) as never,
        lang: "en",
        formatDateTime: adminDateTimeFormat("en"),
    }
    expect(
        warningParams(
            {
                code: "voting-window-days",
                election_id: "dubai",
                message_key: "eventsScreen.warning.votingWindowDays",
                params: {
                    days: 29,
                    expected: 30,
                    start_local: "2028-04-09T00:00",
                    end_local: "2028-05-07T23:00:30",
                    time_zone: "Asia/Dubai",
                },
            },
            {text, zoneLabel: zones.zoneLabel},
            (id) => (id === "dubai" ? "Dubai PCG" : id)
        )
    ).toEqual({
        election: "Dubai PCG",
        days: 29,
        expected: 30,
        start_local: "Apr 09, 2028, 00:00",
        end_local: "May 07, 2028, 23:00",
        time_zone: "GMT+4",
    })
})
describe("new save warnings", () => {
    const zones = jest.requireActual("../../../../ui-core/src/services/timeZones")
    const text = {
        t: ((key: string, options?: {defaultValue?: string}) =>
            options?.defaultValue ?? key) as never,
        lang: "en",
        formatDateTime: adminDateTimeFormat("en"),
    }
    const service = {text, zoneLabel: zones.zoneLabel}
    const name = (id: string) => (id === "honolulu" ? "Honolulu PCG" : id)

    it("words a close at or before the opening", () => {
        expect(
            warningParams(
                {
                    code: "close-before-open",
                    election_id: "honolulu",
                    message_key: "eventsScreen.warning.closeBeforeOpen",
                    params: {
                        start_local: "2028-05-08T01:00",
                        end_local: "2028-05-08T01:00",
                        time_zone: "Pacific/Honolulu",
                    },
                },
                service,
                name
            )
        ).toEqual({
            election: "Honolulu PCG",
            start_local: "May 08, 2028, 01:00",
            end_local: "May 08, 2028, 01:00",
            time_zone: "HST",
        })
    })

    it("words a short last voting day, hours as numbers", () => {
        expect(
            warningParams(
                {
                    code: "short-last-day",
                    election_id: "honolulu",
                    message_key: "eventsScreen.warning.shortLastDay",
                    params: {
                        hours: 1,
                        minimum_hours: 12,
                        end_local: "2028-05-08T01:00",
                        time_zone: "Pacific/Honolulu",
                    },
                },
                service,
                name
            )
        ).toEqual({
            election: "Honolulu PCG",
            hours: 1,
            minimum_hours: 12,
            end_local: "May 08, 2028, 01:00",
            time_zone: "HST",
        })
    })
})

describe("isTooSoonToSign (meta#15852)", () => {
    const now = new Date("2026-12-08T07:21:24Z")
    it("flags a voting opening or closing in the past or within the lead time", () => {
        for (const processor of [
            EventProcessors.START_VOTING_PERIOD,
            EventProcessors.END_VOTING_PERIOD,
        ]) {
            expect(isTooSoonToSign(processor, "2026-11-20T09:00:00Z", now)).toBe(true)
            expect(isTooSoonToSign(processor, "2026-12-08T07:26:24Z", now)).toBe(true)
            expect(isTooSoonToSign(processor, "2026-12-08T07:31:24Z", now)).toBe(false)
            expect(isTooSoonToSign(processor, "2026-12-20T09:00:00Z", now)).toBe(false)
            // A stored time saved unchanged isn't flagged.
            expect(
                isTooSoonToSign(processor, "2026-11-20T09:00:00Z", now, "2026-11-20T09:00:00Z")
            ).toBe(false)
        }
        expect(
            isTooSoonToSign(EventProcessors.START_ENROLLMENT_PERIOD, "2026-11-20T09:00:00Z", now)
        ).toBe(false)
    })
})

it("asks for a fresh gold login before saving a schedule", async () => {
    mockIsGold = false
    render(React.createElement(CreateEvent, props))
    enterTime()
    fireEvent.click(screen.getByText("Save"))
    await waitFor(() => expect(mockReauthWithGold).toHaveBeenCalledWith(window.location.href))
    expect(mockSave).not.toHaveBeenCalled()
})
