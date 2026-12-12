/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {renderHook, waitFor} from "@testing-library/react"
import type {ITransparency} from "../services/vitrine/presentation"
import {ETransparencyMode} from "../services/vitrine/types"
import {useVitrinePolicyState} from "./useVitrinePolicy"

const mockLoad = jest.fn()
const mockPinned = jest.fn()

jest.mock("../services/vitrine/sdk", () => ({loadVitrineSdk: () => mockLoad()}))
jest.mock("../services/vitrine/boothCheck", () => ({
    pinnedPolicy: (...args: unknown[]) => mockPinned(...args),
}))

// What a screen passes: the presentation read afresh, a new object each render.
const fresh = (): ITransparency =>
    ({mode: ETransparencyMode.PUBLIC, vitrine: {policy: "the policy"}}) as unknown as ITransparency

beforeEach(() => {
    mockLoad.mockReset().mockResolvedValue({})
    mockPinned.mockReset().mockReturnValue({ok: true, policy: {id: "p"}})
})

test("a new but equal presentation on each render loads the policy once", async () => {
    const {result, rerender} = renderHook(() => useVitrinePolicyState(fresh()))
    await waitFor(() => expect(result.current.settled).toBe(true))
    for (let i = 0; i < 5; i++) rerender()
    await waitFor(() => expect(result.current.policy).toEqual({id: "p"}))
    expect(mockLoad).toHaveBeenCalledTimes(1)
})

test("another policy loads again", async () => {
    let transparency = fresh()
    const {result, rerender} = renderHook(() => useVitrinePolicyState(transparency))
    await waitFor(() => expect(result.current.settled).toBe(true))
    transparency = {
        mode: ETransparencyMode.PUBLIC,
        vitrine: {policy: "another policy"},
    } as unknown as ITransparency
    rerender()
    await waitFor(() => expect(mockLoad).toHaveBeenCalledTimes(2))
    expect(mockPinned.mock.calls[1][2]).toEqual({policy: "another policy"})
})
