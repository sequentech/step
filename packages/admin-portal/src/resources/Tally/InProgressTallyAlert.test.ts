/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {fireEvent, render, screen} from "@testing-library/react"
import {useGetList} from "react-admin"
import {IN_PROGRESS_TALLY_STATUSES, InProgressTallyAlert} from "./InProgressTallyAlert"
import {ITallyExecutionStatus} from "@/types/ceremonies"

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

const renderAlert = (onOpen = jest.fn()) => {
    render(
        React.createElement(InProgressTallyAlert, {
            tenantId: "tenant-1",
            electionEventId: "event-1",
            onOpen,
        })
    )
    return onOpen
}

describe("InProgressTallyAlert", () => {
    beforeEach(() => {
        useGetListMock.mockReset()
    })

    it("shows nothing when no tally session is in progress", () => {
        useGetListMock.mockReturnValue({data: []} as any)
        renderAlert()
        expect(screen.queryByTestId("in-progress-tally-alert")).toBeNull()
    })

    it("opens the tally session that is in progress", () => {
        useGetListMock.mockReturnValue({
            data: [{id: "tally-1", created_at: "2026-12-01T10:00:00Z"}],
        } as any)
        const onOpen = renderAlert()

        expect(screen.getByText("tally.inProgress.warning")).toBeTruthy()
        fireEvent.click(screen.getByText("tally.inProgress.open"))
        expect(onOpen).toHaveBeenCalledWith("tally-1")
    })

    it("queries only this election event's sessions that are still running", () => {
        useGetListMock.mockReturnValue({data: []} as any)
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
    })
})
