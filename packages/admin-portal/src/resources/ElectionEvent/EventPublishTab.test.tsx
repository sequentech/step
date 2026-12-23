/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// The event's Publish tab as ElectionEventTabs composes it (meta#15804):
// eventPublishTab picks the mode, eventPublishTabComponent the content, and
// the real Lock down now button checks its own permission.
import React from "react"
import {render, screen} from "@testing-library/react"
import type {Sequent_Backend_Election_Event} from "@/gql/graphql"
import {IPermissions} from "@/types/keycloak"
import {eventPublishTabComponent} from "./EventPublishTab"
import {EEventPublishTab, eventPublishTab} from "./publishTabAccess"

const lockdownNow = "electionEventScreen.field.lockdownState.now.start"
let mockRecord: Sequent_Backend_Election_Event | undefined
let mockHeld: string[]
jest.mock("react-admin", () => ({
    useRecordContext: () => mockRecord,
    useNotify: () => jest.fn(),
    useRefresh: () => jest.fn(),
}))
jest.mock("@apollo/client", () => ({
    gql: (s: TemplateStringsArray) => s.join(""),
    useMutation: () => [jest.fn(), {loading: false}],
}))
jest.mock("@/providers/AuthContextProvider", () => ({
    AuthContext: require("react").createContext({
        tenantId: "tenant",
        isAuthorized: (_strict: boolean, tenant: string, role: string) =>
            tenant === "tenant" && mockHeld.includes(role),
    }),
}))
jest.mock("react-i18next", () => ({useTranslation: () => ({t: (key: string) => key})}))
jest.mock("../ScheduledEvents/CreateScheduledEvent", () => ({
    EventProcessors: {
        START_LOCKDOWN_PERIOD: "START_LOCKDOWN_PERIOD",
        END_LOCKDOWN_PERIOD: "END_LOCKDOWN_PERIOD",
    },
}))
// The seals banner reads seals; Publish reads publications. Each has its own tests.
jest.mock("@/components/dashboard/FailedSealsBanner", () => ({
    FailedSealsBanner: () => require("react").createElement("div", {"data-testid": "seals"}),
}))
const mockPublish = jest.fn()
jest.mock("@/resources/Publish/Publish", () => ({
    Publish: (props: {type: string; eventActions?: React.ReactNode}) => {
        mockPublish(props)
        return require("react").createElement(
            "div",
            {"data-testid": "publish"},
            props.type,
            props.eventActions
        )
    },
}))

const event = (archived = false) =>
    ({
        id: "event",
        tenant_id: "tenant",
        is_archived: archived,
        presentation: {},
    }) as unknown as Sequent_Backend_Election_Event

/** What the event page mounts under its Publish tab, or null without the tab. */
const renderPublishTab = (held: IPermissions[], state = {locked: false, archived: false}) => {
    mockHeld = held
    mockRecord = event(state.archived)
    const mode = eventPublishTab((p) => [p].flat().some((r) => held.includes(r)), state)
    const Tab = eventPublishTabComponent(mode)
    if (Tab) {
        render(<Tab showList="list" />)
    }
    return {mode, Tab}
}

beforeEach(() => {
    jest.clearAllMocks()
})

describe("event Publish tab composition (meta#15804)", () => {
    it("gives a scheduler without the Publish tab Lock down now and nothing of Publish", () => {
        const {mode} = renderPublishTab([IPermissions.SCHEDULED_EVENT_WRITE])
        expect(mode).toBe(EEventPublishTab.LOCKDOWN_ONLY)
        expect(screen.getByRole("button", {name: lockdownNow})).toBeTruthy()
        expect(screen.queryByTestId("publish")).toBeNull()
        expect(screen.queryByTestId("seals")).toBeNull()
        expect(mockPublish).not.toHaveBeenCalled()
    })

    it("puts Lock down now on the ordinary Publish toolbar", async () => {
        const {mode} = renderPublishTab([
            IPermissions.ELECTION_EVENT_PUBLISH_TAB,
            IPermissions.SCHEDULED_EVENT_WRITE,
        ])
        expect(mode).toBe(EEventPublishTab.PUBLISH)
        const publish = await screen.findByTestId("publish")
        expect(publish.textContent).toContain("event")
        expect(mockPublish).toHaveBeenCalledWith(expect.objectContaining({showList: "list"}))
        expect(publish.querySelector(".lockdown-now-button")).not.toBeNull()
        expect(screen.getAllByRole("button", {name: lockdownNow})).toHaveLength(1)
        expect(screen.getByTestId("seals")).toBeTruthy()
    })

    it("shows Publish without Lock down now to a publisher who may not schedule", async () => {
        renderPublishTab([IPermissions.ELECTION_EVENT_PUBLISH_TAB])
        expect(await screen.findByTestId("publish")).toBeTruthy()
        expect(screen.queryByRole("button", {name: lockdownNow})).toBeNull()
    })

    it("mounts no tab while locked down, leaving recovery to the lockdown banner", () => {
        const {mode, Tab} = renderPublishTab(
            [IPermissions.ELECTION_EVENT_PUBLISH_TAB, IPermissions.SCHEDULED_EVENT_WRITE],
            {locked: true, archived: false}
        )
        expect(mode).toBe(EEventPublishTab.NONE)
        expect(Tab).toBeNull()
        expect(screen.queryByRole("button", {name: lockdownNow})).toBeNull()
    })

    it("mounts no tab for a user who may neither publish nor schedule", () => {
        const {Tab} = renderPublishTab([IPermissions.PUBLISH_READ])
        expect(Tab).toBeNull()
        expect(mockPublish).not.toHaveBeenCalled()
    })

    it("offers no Lock down now on an archived event", async () => {
        const archived = {locked: false, archived: true}
        expect(renderPublishTab([IPermissions.SCHEDULED_EVENT_WRITE], archived).Tab).toBeNull()
        renderPublishTab(
            [IPermissions.ELECTION_EVENT_PUBLISH_TAB, IPermissions.SCHEDULED_EVENT_WRITE],
            archived
        )
        expect(await screen.findByTestId("publish")).toBeTruthy()
        expect(screen.queryByRole("button", {name: lockdownNow})).toBeNull()
    })
})
