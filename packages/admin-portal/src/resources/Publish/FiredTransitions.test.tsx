/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {cleanup, render, screen} from "@testing-library/react"
import "@testing-library/jest-dom"
import {testI18n} from "@/components/timezones/__fixtures__/testI18n"
import type {IRetainedSignedClose} from "@/types/lifecycle"
import {FiredTransitions} from "./FiredTransitions"
import {closedAuthorized} from "./__stories__/FiredOutcomeFixture"

jest.mock("@sequentech/ui-core", () => ({
    ...jest.requireActual("../../../../ui-core/src/services/timeZones"),
    ...jest.requireActual("../../../../ui-core/src/services/eventTimeZones"),
    ...jest.requireActual("../../../../ui-core/src/types/ScheduledOutcome"),
    ...jest.requireActual("../../../../ui-core/src/types/ElectionEventPresentation"),
    ...jest.requireActual("../../../../ui-core/src/types/CoreTypes"),
    ...jest.requireActual("../../../../ui-core/src/types/VotingChannel"),
}))
const mockI18n = testI18n()
jest.mock("react-i18next", () => ({useTranslation: () => ({t: mockI18n.t, i18n: mockI18n})}))
jest.mock("react-admin", () => ({
    useGetList: (...args: unknown[]) => {
        mockUseGetList(...args)
        return {data: mockEvents}
    },
    useGetOne: (...args: unknown[]) => {
        mockUseGetOne(...args)
        return {data: mockElection}
    },
}))
jest.mock("@/providers/TenantContextProvider", () => ({useTenantStore: () => ["tenant"]}))
jest.mock("@/providers/SettingsContextProvider", () => ({
    SettingsContext: require("react").createContext({
        globalSettings: {QUERY_POLL_INTERVAL_MS: 1234},
    }),
}))
jest.mock("@/components/timezones/useTimeZoneContext", () => ({
    useTimeZoneContext: () => ({zoneOf: () => "Asia/Dubai"}),
}))
jest.mock("@/hooks/useAliasRenderer", () => ({useAliasRenderer: () => () => "Office"}))
jest.mock("@apollo/client", () => ({
    ...jest.requireActual("@apollo/client"),
    useQuery: (_query: unknown, options: unknown) => {
        mockUseQuery(options)
        return {data: {get_scheduled_outcomes: {outcomes: [], retained_closes: mockCloses}}}
    },
}))
const mockUseGetList = jest.fn()
const mockUseQuery = jest.fn()
const mockUseGetOne = jest.fn()
let mockEvents: Array<Record<string, unknown>> = []
let mockCloses: Array<IRetainedSignedClose> = []
let mockElection: Record<string, unknown> | undefined
const post = (
    status: Record<string, string> = {voting_status: "OPEN"},
    votingChannels: Record<string, boolean> | null = {online: true}
) => ({id: "post", status, voting_channels: votingChannels})
const close = (): IRetainedSignedClose => ({
    scheduled_event_id: "close",
    election_id: "post",
    fingerprint: "c4f1e0",
    scheduled_at: "2028-05-08T11:00:00Z",
    channels: ["ONLINE"],
    authorized_by: {request_id: "approval", code: "K7Q-2M", signers: ["Example Officer"]},
})
const show = () => render(<FiredTransitions electionEventId="event" electionId="post" />)
afterEach(cleanup)

describe("retained signed closes in Publish", () => {
    beforeEach(() => {
        mockEvents = []
        mockCloses = []
        mockElection = post()
    })
    it("refreshes the fired cards, signed closes and the Post's status at the configured poll interval", () => {
        show()
        expect(mockUseQuery.mock.calls.at(-1)?.[0]).toMatchObject({pollInterval: 1234})
        expect(mockUseGetList.mock.calls.at(-1)?.[2]).toEqual({refetchInterval: 1234})
        expect(mockUseGetOne.mock.calls.at(-1)?.[2]).toEqual({refetchInterval: 1234})
    })
    it("states the signed close, its configuration and signers in one sentence", () => {
        mockCloses = [close()]
        show()
        expect(screen.getByRole("heading", {name: "Automatic close at Office"})).toBeVisible()
        expect(
            screen.getByText(
                /^Voting closes automatically on .*15:00.* \(signed in configuration K7Q-2M by Example Officer\)\. Changing the schedule won't move this; it needs a new signed configuration\.$/
            )
        ).toBeVisible()
        expect(screen.getByText("Channels: Online.")).toBeVisible()
        expect(screen.queryByText(/authorized by/i)).not.toBeInTheDocument()
    })
    it("keeps an event-wide close of the next year on an open Post, with only its enabled channels", () => {
        mockCloses = [
            {...close(), scheduled_at: "2027-12-20T09:00:00Z", channels: ["ONLINE", "KIOSK"]},
        ]
        show()
        expect(screen.getByText(/^Voting closes automatically on .*2027.*13:00/)).toBeVisible()
        expect(screen.getByText("Channels: Online.")).toBeVisible()
        expect(screen.queryByText(/Kiosk/)).not.toBeInTheDocument()
    })
    it.each([
        ["closed", post({voting_status: "CLOSED"})],
        [
            "sealed",
            post(
                {voting_status: "CLOSED", kiosk_voting_status: "CLOSED"},
                {online: true, kiosk: true}
            ),
        ],
    ])("hides the notice on a %s Post", (_state, election) => {
        mockElection = election
        mockCloses = [{...close(), channels: ["ONLINE", "KIOSK"]}]
        show()
        expect(screen.queryByTestId("retained-close-close-post")).not.toBeInTheDocument()
        expect(screen.queryByTestId("fired-transitions")).not.toBeInTheDocument()
    })
    it("hides the notice once every channel closed after the deadline", () => {
        mockElection = post({voting_status: "CLOSED"})
        mockCloses = [{...close(), scheduled_at: "2026-01-08T11:00:00Z"}]
        show()
        expect(screen.queryByTestId("retained-close-close-post")).not.toBeInTheDocument()
    })
    it("says the time has passed while a covered channel is still open after the deadline", () => {
        mockCloses = [{...close(), scheduled_at: "2026-01-08T11:00:00Z"}]
        show()
        expect(
            screen.getByText(/This time has passed, but the close hasn't been recorded yet/)
        ).toBeVisible()
    })
    it("lists only the channels the Post enables within the deadline's scope", () => {
        mockElection = post({voting_status: "OPEN"}, {online: true, kiosk: false})
        mockCloses = [{...close(), channels: ["ONLINE", "KIOSK"]}]
        show()
        expect(screen.getByText("Channels: Online.")).toBeVisible()
    })
    it("lists only the covered channels that aren't closed yet", () => {
        mockElection = post(
            {voting_status: "OPEN", kiosk_voting_status: "CLOSED"},
            {online: true, kiosk: true}
        )
        mockCloses = [{...close(), channels: ["ONLINE", "KIOSK"]}]
        show()
        expect(screen.getByText("Channels: Online.")).toBeVisible()
    })
    it.each([
        ["every enabled channel", {online: true, kiosk: true}, "Channels: Online, Kiosk."],
        ["online when the Post sets no channels", null, "Channels: Online."],
    ])("reads a close with no channel scope as %s", (_case, votingChannels, text) => {
        mockElection = post({voting_status: "OPEN"}, votingChannels)
        mockCloses = [{...close(), channels: null}]
        show()
        expect(screen.getByText(text)).toBeVisible()
    })
    it.each([
        ["the Post enables none of its channels", post(), ["KIOSK"]],
        ["the Post hasn't loaded", undefined, ["ONLINE"]],
    ])("hides the notice when %s", (_case, election, channels) => {
        mockElection = election
        mockCloses = [{...close(), channels}]
        show()
        expect(screen.queryByTestId("retained-close-close-post")).not.toBeInTheDocument()
    })
    it("records a processed close as history, without a warning, on a closed Post", () => {
        mockElection = post({voting_status: "CLOSED"})
        mockCloses = [{...close(), fired_at: "2028-05-08T11:05:00Z"}]
        show()
        expect(screen.getByRole("heading", {name: /^Signed close ran on .*15:05/})).toBeVisible()
        expect(screen.queryByTestId("closed-on-schedule")).not.toBeInTheDocument()
        expect(
            screen.getByText(
                /^It was set for .*15:00.* \(signed in configuration K7Q-2M by Example Officer\)\. The voting status and audit log show what it changed\.$/
            )
        ).toBeVisible()
        expect(screen.queryByText(/^Channels:/)).not.toBeInTheDocument()
        expect(screen.queryByText(/Voting closes automatically/)).not.toBeInTheDocument()
    })
    it("deduplicates the same signed live record while retaining its actual result and deadline", () => {
        const post = {...closedAuthorized("post", "close"), authorized_by: close().authorized_by}
        mockEvents = [
            {
                id: "close",
                event_processor: "END_VOTING_PERIOD",
                event_payload: {election_id: "post"},
                annotations: {fired_outcome: {at: "2028-05-08T11:05:00Z", posts: [post]}},
            },
        ]
        mockCloses = [{...close(), fired_at: "2028-05-08T11:05:00Z"}]
        show()
        expect(screen.getByTestId("closed-on-schedule")).toBeVisible()
        expect(screen.queryByText(/Signed close ran/)).not.toBeInTheDocument()
        expect(screen.getByText(/^Signed closing time: .*15:00/)).toBeVisible()
    })
    it("keeps the recorded target and action after editing the live row", () => {
        const post = {...closedAuthorized("post", "close"), authorized_by: close().authorized_by}
        mockEvents = [
            {
                id: "close",
                event_processor: "START_ENROLLMENT_PERIOD",
                event_payload: {election_id: "other"},
                annotations: {fired_outcome: {at: "2028-05-08T11:05:00Z", posts: [post]}},
            },
        ]
        mockCloses = [{...close(), fired_at: "2028-05-08T11:05:00Z"}]
        show()
        expect(screen.getByTestId("closed-on-schedule")).toBeVisible()
        expect(screen.queryByTestId("opened-on-schedule")).not.toBeInTheDocument()
        expect(screen.queryByText(/Signed close ran/)).not.toBeInTheDocument()
    })

    it("keeps a refused edited-row result beside the retained processed deadline", () => {
        const post = {
            ...closedAuthorized("post", "close"),
            outcome: "refused",
            fingerprint: "edited",
        }
        mockEvents = [
            {
                id: "close",
                event_processor: "END_VOTING_PERIOD",
                event_payload: {election_id: "post"},
                cron_config: {scheduled_date: "2028-05-08T17:00:00Z"},
                annotations: {fired_outcome: {at: "2028-05-08T11:05:00Z", posts: [post]}},
            },
        ]
        mockCloses = [{...close(), fired_at: "2028-05-08T11:05:00Z"}]
        show()
        expect(screen.getByTestId("closed-on-schedule")).toBeVisible()
        expect(screen.getByRole("heading", {name: /^Signed close ran on/})).toBeVisible()
        expect(screen.getByText(/^It was set for .*15:00.*K7Q-2M/)).toBeVisible()
    })
})
