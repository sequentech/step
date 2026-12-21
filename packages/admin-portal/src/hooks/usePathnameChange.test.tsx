/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {act, renderHook} from "@testing-library/react"
import {MemoryRouter, useNavigate} from "react-router-dom"
import {usePathnameChange} from "./usePathnameChange"

// React Router needs the encoders that jsdom lacks.
jest.mock("react-router-dom", () => {
    const {TextEncoder, TextDecoder} = jest.requireActual("node:util")
    Object.assign(globalThis, {TextEncoder, TextDecoder})
    return jest.requireActual("react-router-dom")
})

const wrapper = ({children}: {children: React.ReactNode}) => (
    <MemoryRouter initialEntries={["/events/one?tabId=tally"]}>{children}</MemoryRouter>
)

function renderWatcher() {
    const onChange = jest.fn()
    const hook = renderHook(
        () => {
            usePathnameChange(onChange)
            return useNavigate()
        },
        {wrapper}
    )
    return {onChange, hook}
}

describe("usePathnameChange", () => {
    it("is not called when the component mounts", () => {
        const {onChange} = renderWatcher()
        expect(onChange).not.toHaveBeenCalled()
    })

    it("is not called when the component mounts again at the same pathname", () => {
        const {onChange, hook} = renderWatcher()
        hook.unmount()
        renderHook(() => usePathnameChange(onChange), {wrapper})
        expect(onChange).not.toHaveBeenCalled()
    })

    it("is not called for a new search or hash on the same pathname", () => {
        const {onChange, hook} = renderWatcher()
        act(() => hook.result.current("/events/one?tabId=keys#top"))
        expect(onChange).not.toHaveBeenCalled()
    })

    it("is called once for each new pathname", () => {
        const {onChange, hook} = renderWatcher()
        act(() => hook.result.current("/events/two"))
        expect(onChange).toHaveBeenCalledTimes(1)
        hook.rerender()
        expect(onChange).toHaveBeenCalledTimes(1)
        act(() => hook.result.current("/events/one"))
        expect(onChange).toHaveBeenCalledTimes(2)
    })
})
