/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {renderHook, waitFor} from "@testing-library/react"
import {useSupportReference} from "./useSupportReference"

const mockSupportReferenceOf = jest.fn()

jest.mock("./supportReference", () => ({
    supportReferenceOf: (applicationId: string) => mockSupportReferenceOf(applicationId),
}))

beforeEach(() => {
    mockSupportReferenceOf.mockReset()
    mockSupportReferenceOf.mockImplementation(async (applicationId: string) =>
        applicationId === "application-a" ? "7F3A-91C2" : "0B4D-22XY"
    )
})

it("gives no reference without an application", () => {
    const {result} = renderHook(() => useSupportReference(null))
    expect(result.current).toBeNull()
    expect(mockSupportReferenceOf).not.toHaveBeenCalled()
})

it("gives the application's reference, never the one of the application shown before", async () => {
    const {result, rerender} = renderHook(({id}) => useSupportReference(id), {
        initialProps: {id: "application-a"},
    })
    await waitFor(() => expect(result.current).toBe("7F3A-91C2"))
    rerender({id: "application-b"})
    expect(result.current).toBeNull()
    await waitFor(() => expect(result.current).toBe("0B4D-22XY"))
})

it("gives no reference where the browser can't hash", async () => {
    mockSupportReferenceOf.mockRejectedValue(new Error("no Web Crypto"))
    const {result} = renderHook(() => useSupportReference("application-a"))
    await waitFor(() => expect(mockSupportReferenceOf).toHaveBeenCalledTimes(1))
    expect(result.current).toBeNull()
})
