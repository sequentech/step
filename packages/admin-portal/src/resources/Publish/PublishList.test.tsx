/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {render, screen} from "@testing-library/react"
import {AdminContext, testDataProvider, type DataProvider, type RaRecord} from "react-admin"
import {PublishList} from "./PublishList"
import {PublishStatus} from "./EPublishStatus"
import {EPublishType} from "./EPublishType"
import type {IChannelButtonInfo} from "@sequentech/ui-core"

// The first render loads Material UI and react-admin: slow on a cold runner.
jest.setTimeout(20_000)

// React Admin's menu links use react-hotkeys-hook, published only as an ES
// module that this Jest setup does not transform; no hotkey is under test.
jest.mock("react-hotkeys-hook", () => ({useHotkeys: () => ({current: null})}))
// The real react-admin List: its empty page, which drops the toolbar, is what is under test.
jest.mock("react-admin", () => {
    const {TextEncoder, TextDecoder} = jest.requireActual("node:util")
    Object.assign(globalThis, {TextEncoder, TextDecoder})
    return jest.requireActual("react-admin")
})
jest.mock("react-i18next", () => ({
    useTranslation: () => ({t: (key: string) => key, i18n: {language: "en"}}),
}))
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
let mockCanReadPublish = true
jest.mock("./usePublishPermissions", () => ({
    usePublishPermissions: () => ({canReadPublish: mockCanReadPublish, canPublishCreate: true}),
}))
// Which toolbar the list shows; its buttons have their own tests.
jest.mock("./PublishActions", () => ({
    PublishActions: ({
        type,
        publishType,
        eventActions,
    }: {
        type: string
        publishType: string
        eventActions?: React.ReactNode
    }) =>
        require("react").createElement(
            "div",
            {"data-testid": "publish-actions"},
            `${publishType}:${type}`,
            eventActions
        ),
}))
jest.mock("@sequentech/ui-essentials", () => ({Dialog: () => null, IconButton: () => null}), {
    virtual: true,
})
jest.mock("@mui/icons-material", () => ({
    Add: () => null,
    Visibility: () => null,
    Preview: () => null,
    Publish: () => null,
}))
jest.mock("./usePublicationTasks", () => ({
    usePublicationTasks: () => ({getTask: () => undefined, getStatus: () => undefined}),
}))
jest.mock("./PublicationStatusCell", () => ({PublicationStatusCell: () => null}))
jest.mock("@/components/ActionButons", () => ({ActionsColumn: () => null}))
jest.mock("@/components/AdminDateTime", () => ({AdminDateField: () => null}))

const channel = {is_channel_enabled: true, status: "OPEN"} as IChannelButtonInfo

const renderList = (
    publishType: EPublishType.Election | EPublishType.Event,
    data: RaRecord[],
    eventActions?: React.ReactNode
) =>
    render(
        <AdminContext
            dataProvider={testDataProvider({
                getList: async () => ({data, total: data.length}),
            } as Partial<DataProvider>)}
        >
            <PublishList
                status={PublishStatus.Started}
                publishType={publishType}
                canRead
                canWrite
                electionStatus={null}
                electionPresentation={null}
                electionEventId="event"
                electionId={publishType === EPublishType.Election ? "post" : undefined}
                kioskModeEnabled={channel}
                onlineModeEnabled={channel}
                earlyVotingEnabled={channel}
                telephoneVotingEnabled={channel}
                changingStatus={false}
                onGenerate={jest.fn()}
                onChangeStatus={jest.fn()}
                onView={jest.fn()}
                onFollow={jest.fn()}
                onReview={jest.fn()}
                onPreview={jest.fn()}
                eventActions={eventActions}
            />
        </AdminContext>
    )

beforeEach(() => {
    mockCanReadPublish = true
})

describe("The event's own actions on its Publish tab (meta#15804)", () => {
    const action = <button>event action</button>

    it("passes them to the toolbar once there is a publication", async () => {
        renderList(
            EPublishType.Event,
            [{id: "publication", is_generated: true, created_at: "2026-12-06T00:00:00Z"}],
            action
        )
        expect(await screen.findByText("publication")).toBeTruthy()
        expect(screen.getAllByTestId("publish-actions").map((row) => row.textContent)).toEqual([
            "event:listevent action",
        ])
        expect(screen.getAllByRole("button", {name: "event action"})).toHaveLength(1)
    })

    it("passes them to the status row with no publication", async () => {
        renderList(EPublishType.Event, [], action)
        expect(await screen.findByText("publish.empty.header")).toBeTruthy()
        expect(screen.getAllByTestId("publish-actions").map((row) => row.textContent)).toEqual([
            "event:statusevent action",
        ])
    })

    it("keeps them without publish-read, with no publication list", () => {
        mockCanReadPublish = false
        renderList(EPublishType.Event, [], action)
        expect(screen.getByText("publish.empty.header")).toBeTruthy()
        expect(screen.queryByTestId("publish-actions")).toBeNull()
        expect(screen.getAllByRole("button", {name: "event action"})).toHaveLength(1)
    })

    it("never shows them on a Post's tab without publish-read", () => {
        mockCanReadPublish = false
        renderList(EPublishType.Election, [], action)
        expect(screen.queryByRole("button", {name: "event action"})).toBeNull()
    })
})

describe("PublishList with no publication (meta#15766)", () => {
    it.each([EPublishType.Event, EPublishType.Election] as const)(
        "keeps the %s's voting status row",
        async (publishType) => {
            renderList(publishType, [])
            expect(await screen.findByText("publish.empty.header")).toBeTruthy()
            expect(screen.getAllByTestId("publish-actions").map((row) => row.textContent)).toEqual([
                `${publishType}:status`,
            ])
        }
    )

    it("shows the whole toolbar once there is a publication", async () => {
        renderList(EPublishType.Event, [
            {id: "publication", is_generated: true, created_at: "2026-12-06T00:00:00Z"},
        ])
        expect(await screen.findByText("publication")).toBeTruthy()
        expect(screen.getAllByTestId("publish-actions").map((row) => row.textContent)).toEqual([
            "event:list",
        ])
        expect(screen.queryByText("publish.empty.header")).toBeNull()
    })
})
