/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {fireEvent, render, screen} from "@testing-library/react"
import {TallyBallotInclusion} from "./TallyBallotInclusion"
import type {InclusionLookup} from "@/services/TallyBallotInclusion"

jest.mock("react-i18next", () => ({
    useTranslation: () => ({t: (key: string) => key}),
}))

const KEY = "tally.publicVerification.inclusion"
const EVENT = "e7d6c5b4-a392-4180-9f6e-5d4c3b2a1908"
const SESSION = "5a4b3c2d-1e0f-4a9b-8c7d-6e5f4a3b2c1d"

const ask = (typed: string) => {
    fireEvent.change(screen.getByLabelText(`${KEY}.ballotId`), {target: {value: typed}})
    fireEvent.click(screen.getByRole("button", {name: `${KEY}.check`}))
}

const renderWith = (lookup?: InclusionLookup, finished = true) =>
    render(
        <TallyBallotInclusion
            electionEventId={EVENT}
            tallySessionId={SESSION}
            finished={finished}
            lookup={lookup}
        />
    )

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
        expect(
            (screen.getByLabelText(`${KEY}.ballotId`) as HTMLInputElement).disabled
        ).toBe(true)
    })
})
