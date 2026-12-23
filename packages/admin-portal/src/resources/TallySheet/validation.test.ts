// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {normalizeAreaContestResults, outOfRangeCountErrors} from "./validation"

describe("normalizeAreaContestResults", () => {
    it("converts numeric strings before values cross the Rust/WASM boundary", () => {
        const normalized = normalizeAreaContestResults({
            area_id: "area-1",
            contest_id: "contest-1",
            total_votes: "12",
            total_valid_votes: "10",
            invalid_votes: {
                total_invalid: "2",
                implicit_invalid: "1",
                explicit_invalid: "1",
            },
            total_blank_votes: "3",
            census: "20",
            candidate_results: {
                "candidate-1": {
                    candidate_id: "candidate-1",
                    total_votes: "7",
                },
            },
        } as unknown as Parameters<typeof normalizeAreaContestResults>[0])

        expect(normalized).toEqual({
            area_id: "area-1",
            contest_id: "contest-1",
            total_votes: 12,
            total_valid_votes: 10,
            invalid_votes: {
                total_invalid: 2,
                implicit_invalid: 1,
                explicit_invalid: 1,
            },
            total_blank_votes: 3,
            census: 20,
            candidate_results: {
                "candidate-1": {
                    candidate_id: "candidate-1",
                    total_votes: 7,
                },
            },
        })
    })

    it("turns cleared and invalid counts into absent optional values", () => {
        const normalized = normalizeAreaContestResults({
            area_id: "area-1",
            contest_id: "contest-1",
            total_votes: "0",
            total_valid_votes: "",
            total_blank_votes: "not-a-number",
            candidate_results: {},
        } as unknown as Parameters<typeof normalizeAreaContestResults>[0])

        expect(normalized.total_votes).toBe(0)
        expect(normalized.total_valid_votes).toBeUndefined()
        expect(normalized.total_blank_votes).toBeUndefined()
    })
})

describe("outOfRangeCountErrors", () => {
    it("reports the counts the form cannot hold instead of dropping them", () => {
        const errors = outOfRangeCountErrors({
            area_id: "area-1",
            contest_id: "contest-1",
            total_votes: 1,
            census: "9007199254740993",
            candidate_results: {
                "candidate-1": {
                    candidate_id: "candidate-1",
                    total_votes: 2 ** 53,
                },
            },
        } as unknown as Parameters<typeof outOfRangeCountErrors>[0])

        expect(errors.map((error) => error.code)).toEqual([
            "tally_count_out_of_range",
            "tally_count_out_of_range",
        ])
        expect(errors.map((error) => error.params?.count)).toEqual([
            "9007199254740993",
            "9007199254740992",
        ])
    })

    it("accepts the largest count the form holds", () => {
        expect(
            outOfRangeCountErrors({
                area_id: "area-1",
                contest_id: "contest-1",
                total_votes: Number.MAX_SAFE_INTEGER,
                candidate_results: {},
            } as unknown as Parameters<typeof outOfRangeCountErrors>[0])
        ).toEqual([])
    })
})
