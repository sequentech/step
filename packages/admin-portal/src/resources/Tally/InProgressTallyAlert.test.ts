/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {fireEvent, render, screen} from "@testing-library/react"
import {useGetList, UseGetListHookValue} from "react-admin"
import {IN_PROGRESS_TALLY_STATUSES, InProgressTallyAlert} from "./InProgressTallyAlert"
import {ITallyExecutionStatus} from "@/types/ceremonies"
import {Sequent_Backend_Tally_Session} from "@/gql/graphql"

jest.mock("react-admin", () => ({
    useGetList: jest.fn(),
}))
jest.mock("react-i18next", () => ({
    useTranslation: () => ({
        t: (key: string) => key,
    }),
}))
jest.mock("@/hooks/useZonedFormat", () => ({
    useEventZonedFormat: () => ({format: (value: string) => value}),
}))

const useGetListMock = jest.mocked(useGetList)

const tallySession = (id: string, createdAt: string) =>
    ({id, created_at: createdAt}) as Sequent_Backend_Tally_Session

const listResult = (data: Sequent_Backend_Tally_Session[]) =>
    ({data, total: data.length, isLoading: false}) as Partial<
        UseGetListHookValue<Sequent_Backend_Tally_Session>
    > as UseGetListHookValue<Sequent_Backend_Tally_Session>

const renderAlert = (onOpen: (tallySessionId: string) => void = jest.fn()) => {
    render(
        React.createElement(InProgressTallyAlert, {
            tenantId: "tenant-1",
            electionEventId: "event-1",
            onOpen,
        })
    )
}

describe("InProgressTallyAlert", () => {
    beforeEach(() => {
        useGetListMock.mockReset()
    })

    it("shows nothing when no tally session is in progress", () => {
        useGetListMock.mockReturnValue(listResult([]))
        renderAlert()
        expect(screen.queryByTestId("in-progress-tally-alert")).toBeNull()
    })

    it("opens the tally session that is in progress", () => {
        useGetListMock.mockReturnValue(
            listResult([tallySession("tally-1", "2026-12-01T10:00:00Z")])
        )
        const onOpen = jest.fn()
        renderAlert(onOpen)

        expect(screen.getByText("tally.inProgress.warning")).toBeTruthy()
        fireEvent.click(screen.getByText("tally.inProgress.open"))
        expect(onOpen).toHaveBeenCalledWith("tally-1")
    })

    it("queries only this election event's sessions that are still running", () => {
        useGetListMock.mockReturnValue(listResult([]))
        renderAlert()

        const [resource, params] = useGetListMock.mock.calls[0]
        expect(resource).toBe("sequent_backend_tally_session")
        expect(params?.filter).toMatchObject({
            tenant_id: "tenant-1",
            election_event_id: "event-1",
            execution_status: {value: {_in: IN_PROGRESS_TALLY_STATUSES}},
        })
        expect(IN_PROGRESS_TALLY_STATUSES).not.toContain(ITallyExecutionStatus.SUCCESS)
        expect(IN_PROGRESS_TALLY_STATUSES).not.toContain(ITallyExecutionStatus.CANCELLED)
        expect(IN_PROGRESS_TALLY_STATUSES).not.toContain(ITallyExecutionStatus.NOT_STARTED)
    })
})
