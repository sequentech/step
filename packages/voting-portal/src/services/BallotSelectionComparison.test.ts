// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import type {BallotSelection, IDecodedVoteContest} from "@sequentech/ui-core"
import {isSameBallotSelection} from "./BallotSelectionComparison"

const contest = (
    id: string,
    marks: Record<string, number>,
    flags: Partial<IDecodedVoteContest> = {}
): IDecodedVoteContest => ({
    contest_id: id,
    is_explicit_invalid: false,
    is_decline_to_vote: false,
    is_blank_ballot: false,
    invalid_errors: [],
    invalid_alerts: [],
    choices: ["a", "b"].map((choice) => ({id: choice, selected: marks[choice] ?? -1})),
    ...flags,
})

describe("isSameBallotSelection", () => {
    const ballot: BallotSelection = [contest("first", {a: 0}), contest("second", {a: 0, b: 1})]

    it("ignores the order of contests and choices, and choices without a mark", () => {
        const other = [contest("second", {b: 1, a: 0}), contest("first", {a: 0})]
        other[0].choices.reverse()
        other[1].choices = other[1].choices.filter(({id}) => id === "a")
        expect(isSameBallotSelection(ballot, other)).toBe(true)
    })

    it.each<[string, BallotSelection]>([
        ["another candidate", [contest("first", {b: 0}), ballot[1]]],
        ["one more candidate", [contest("first", {a: 0, b: 1}), ballot[1]]],
        ["another rank", [ballot[0], contest("second", {a: 1, b: 0})]],
        ["an invalid flag", [contest("first", {a: 0}, {is_explicit_invalid: true}), ballot[1]]],
        ["a declined flag", [contest("first", {a: 0}, {is_decline_to_vote: true}), ballot[1]]],
        ["a blank flag", [contest("first", {a: 0}, {is_blank_ballot: true}), ballot[1]]],
        ["a missing contest", [ballot[0]]],
    ])("differs for %s", (_, other) => {
        expect(isSameBallotSelection(ballot, other)).toBe(false)
    })

    it("differs for another write-in text", () => {
        const written = (text: string) => [
            contest("first", {}, {choices: [{id: "a", selected: 0, write_in_text: text}]}),
        ]
        expect(isSameBallotSelection(written("Ana"), written("Eva"))).toBe(false)
    })
})
