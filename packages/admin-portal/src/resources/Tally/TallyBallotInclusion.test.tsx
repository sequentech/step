/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {act, fireEvent, render, screen, waitFor} from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import {
    MAX_REFERENCE_LENGTH,
    TallyBallotInclusion,
    TallyBallotInclusionDrawer,
} from "./TallyBallotInclusion"
import type {InclusionLookup} from "@/services/TallyBallotInclusion"

jest.mock("react-i18next", () => ({
    useTranslation: () => ({t: (key: string) => key}),
}))

const KEY = "tally.publicVerification.inclusion"
const EVENT = "e7d6c5b4-a392-4180-9f6e-5d4c3b2a1908"
const OTHER_EVENT = "0b7e3c2a-5d4f-4e8a-b1c9-7f2d6e5a4b30"
const SESSION = "5a4b3c2d-1e0f-4a9b-8c7d-6e5f4a3b2c1d"
const OTHER_SESSION = "3d2a9c41-7b6e-4f10-8c5d-2e9f1a0b6c70"
/** A synthetic full ballot hash: 64 hex digits. */
const HASH = "0123456789abcdef".repeat(4)

const field = () => screen.getByLabelText(`${KEY}.ballotId`) as HTMLInputElement

const ask = (typed: string) => {
    fireEvent.change(field(), {target: {value: typed}})
    fireEvent.click(screen.getByRole("button", {name: `${KEY}.check`}))
}

const section = (
    lookup?: InclusionLookup,
    finished = true,
    scope = {electionEventId: EVENT, tallySessionId: SESSION}
) => <TallyBallotInclusion {...scope} finished={finished} lookup={lookup} />

const renderWith = (lookup?: InclusionLookup, finished = true) => render(section(lookup, finished))

/** A lookup whose answer the test gives when it wants. */
const pending = () => {
    let answer!: (value: unknown) => void
    const lookup = jest.fn(
        () =>
            new Promise((resolve) => {
                answer = resolve
            })
    )
    return {lookup, answer: (value: unknown) => answer(value)}
}

describe("TallyBallotInclusion", () => {
    it("fails closed by default: no evidence, never included", async () => {
        renderWith()
        ask("ftbe-mhrx")
        expect(await screen.findByText(`${KEY}.unavailable.no_evidence`)).toBeTruthy()
        expect(screen.queryByText(`${KEY}.included`)).toBeNull()
    })

    it("asks for the normalized Ballot ID in this tally session", async () => {
        const lookup = jest.fn(async () => ({status: "included"}))
        renderWith(lookup)
        ask(" ftbemhrx ")
        expect(await screen.findByText(`${KEY}.included`)).toBeTruthy()
        expect(lookup).toHaveBeenCalledWith({
            electionEventId: EVENT,
            tallySessionId: SESSION,
            ballotId: "FTBE-MHRX",
        })
    })

    it("takes a whole 64-digit ballot hash typed in full", async () => {
        const lookup = jest.fn(async () => ({status: "included"}))
        renderWith(lookup)
        expect(field().maxLength).toBe(MAX_REFERENCE_LENGTH)
        expect(MAX_REFERENCE_LENGTH).toBeGreaterThanOrEqual(64 + 8)
        // Typed key by key, as an officer would: nothing is cut off.
        await userEvent.type(field(), HASH.toUpperCase())
        expect(field().value).toBe(HASH.toUpperCase())
        fireEvent.click(screen.getByRole("button", {name: `${KEY}.check`}))
        expect(await screen.findByText(`${KEY}.included`)).toBeTruthy()
        expect(lookup).toHaveBeenCalledWith({
            electionEventId: EVENT,
            tallySessionId: SESSION,
            ballotId: HASH,
        })
    })

    it("takes a ballot hash with the whitespace a copy brings around it", async () => {
        const lookup = jest.fn(async () => ({status: "absent"}))
        renderWith(lookup)
        const pasted = `  ${HASH}  `
        await userEvent.type(field(), pasted)
        expect(field().value).toBe(pasted)
        fireEvent.click(screen.getByRole("button", {name: `${KEY}.check`}))
        expect(await screen.findByText(`${KEY}.absent`)).toBeTruthy()
        expect(lookup).toHaveBeenCalledWith(expect.objectContaining({ballotId: HASH}))
    })

    it("does not ask for a hash one digit short or long", async () => {
        const lookup = jest.fn(async () => ({status: "included"}))
        renderWith(lookup)
        for (const typed of [HASH.slice(1), `${HASH}0`]) {
            ask(typed)
            expect(await screen.findByText(`${KEY}.malformed`)).toBeTruthy()
        }
        expect(lookup).not.toHaveBeenCalled()
    })

    it("tells absent from complete evidence apart from unavailable", async () => {
        renderWith(async () => ({status: "absent"}))
        ask("FTBE-MHRX")
        expect(await screen.findByText(`${KEY}.absent`)).toBeTruthy()
    })

    it("shows nothing of the ballot the answer might carry", async () => {
        renderWith(async () => ({
            status: "included",
            voter_id: "synthetic-voter-17",
            choices: ["synthetic-candidate"],
        }))
        ask("FTBE-MHRX")
        await screen.findByText(`${KEY}.included`)
        expect(screen.queryByText(/synthetic-voter-17/)).toBeNull()
        expect(screen.queryByText(/synthetic-candidate/)).toBeNull()
    })

    it("does not ask for what is no Ballot ID, such as a ballot hash prefix", async () => {
        const lookup = jest.fn(async () => ({status: "included"}))
        renderWith(lookup)
        ask("abcdef0123")
        expect(await screen.findByText(`${KEY}.malformed`)).toBeTruthy()
        expect(lookup).not.toHaveBeenCalled()
    })

    it("reports a failed lookup as unavailable", async () => {
        renderWith(async () => {
            throw new Error("network")
        })
        ask("FTBE-MHRX")
        expect(await screen.findByText(`${KEY}.unavailable.error`)).toBeTruthy()
    })

    it("waits for the tally to finish", () => {
        renderWith(undefined, false)
        expect(field().disabled).toBe(true)
    })

    it("keeps its verdict across a rerender of the same question", async () => {
        const lookup = jest.fn(async () => ({status: "included"}))
        const view = renderWith(lookup)
        ask("FTBE-MHRX")
        await screen.findByText(`${KEY}.included`)
        // The parent renders again with a new lookup function, same scope.
        view.rerender(section(jest.fn(async () => ({status: "absent"}))))
        expect(screen.getByText(`${KEY}.included`)).toBeTruthy()
        expect(field().value).toBe("FTBE-MHRX")
    })

    it("forgets the verdict and the question in another tally or event", async () => {
        const lookup = jest.fn(async () => ({status: "included"}))
        const view = renderWith(lookup)
        for (const scope of [
            {electionEventId: EVENT, tallySessionId: OTHER_SESSION},
            {electionEventId: OTHER_EVENT, tallySessionId: OTHER_SESSION},
        ]) {
            ask("FTBE-MHRX")
            await screen.findByText(`${KEY}.included`)
            view.rerender(section(lookup, true, scope))
            expect(screen.queryByText(`${KEY}.included`)).toBeNull()
            expect(field().value).toBe("")
        }
    })

    it("forgets the verdict when the tally is no longer finished", async () => {
        const view = renderWith(async () => ({status: "absent"}))
        ask("FTBE-MHRX")
        await screen.findByText(`${KEY}.absent`)
        view.rerender(section(async () => ({status: "absent"}), false))
        expect(screen.queryByText(`${KEY}.absent`)).toBeNull()
    })

    it("drops an answer about the previous tally", async () => {
        const {lookup, answer} = pending()
        const view = renderWith(lookup)
        ask("FTBE-MHRX")
        await waitFor(() => expect(lookup).toHaveBeenCalledTimes(1))
        view.rerender(
            section(lookup, true, {electionEventId: EVENT, tallySessionId: OTHER_SESSION})
        )
        await act(async () => answer({status: "included"}))
        expect(screen.queryByText(`${KEY}.included`)).toBeNull()
        expect(screen.queryByText(`${KEY}.checking`)).toBeNull()
    })
})

describe("TallyBallotInclusionDrawer", () => {
    const drawer = (open: boolean, onClose = jest.fn(), lookup?: InclusionLookup) => (
        <TallyBallotInclusionDrawer
            open={open}
            onClose={onClose}
            electionEventId={EVENT}
            tallySessionId={SESSION}
            finished
            lookup={lookup}
        />
    )

    it("opens as a named right-side dialog with the field focused", () => {
        render(drawer(true))
        const dialog = screen.getByRole("dialog", {name: `${KEY}.title`})
        expect(dialog.className).toContain("MuiDrawer-paperAnchorRight")
        expect(document.activeElement).toBe(field())
    })

    it("closes on Escape and on its close button", async () => {
        const onClose = jest.fn()
        render(drawer(true, onClose))
        await userEvent.keyboard("{Escape}")
        expect(onClose).toHaveBeenCalledTimes(1)
        fireEvent.click(screen.getByRole("button", {name: `${KEY}.close`}))
        expect(onClose).toHaveBeenCalledTimes(2)
    })

    it("shows no verdict once closed, nor when opened again", async () => {
        const lookup = jest.fn(async () => ({status: "included"}))
        const view = render(drawer(true, jest.fn(), lookup))
        ask("FTBE-MHRX")
        await screen.findByText(`${KEY}.included`)
        view.rerender(drawer(false, jest.fn(), lookup))
        expect(screen.queryByText(`${KEY}.included`)).toBeNull()
        view.rerender(drawer(true, jest.fn(), lookup))
        expect(screen.queryByText(`${KEY}.included`)).toBeNull()
        expect(field().value).toBe("")
    })

    it("drops an answer that arrives after it closed", async () => {
        const {lookup, answer} = pending()
        const view = render(drawer(true, jest.fn(), lookup))
        ask("FTBE-MHRX")
        await waitFor(() => expect(lookup).toHaveBeenCalledTimes(1))
        view.rerender(drawer(false, jest.fn(), lookup))
        await act(async () => answer({status: "included"}))
        view.rerender(drawer(true, jest.fn(), lookup))
        expect(screen.queryByText(`${KEY}.included`)).toBeNull()
        expect(screen.queryByText(`${KEY}.checking`)).toBeNull()
    })
})
