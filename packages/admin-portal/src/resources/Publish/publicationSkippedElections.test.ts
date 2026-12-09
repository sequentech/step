// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {parseSkippedElections, skippedElectionsFromAnnotations} from "./publicationSkippedElections"

const MADRID = {
    election_id: "33333333-3333-4333-8333-333333333331",
    election_name: "Madrid Post",
    reason: "keys-ceremony-missing",
}
const LISBON = {
    election_id: "33333333-3333-4333-8333-333333333332",
    election_name: "Lisbon Post",
    reason: "keys-ceremony-unfinished",
}

describe("skippedElectionsFromAnnotations", () => {
    it("reads the elections an event publication leaves out", () => {
        expect(
            skippedElectionsFromAnnotations({other: 1, skipped_elections: [MADRID, LISBON]})
        ).toEqual([MADRID, LISBON])
    })

    it("keeps an election without a name, to be named by its id", () => {
        expect(
            skippedElectionsFromAnnotations({
                skipped_elections: [{election_id: MADRID.election_id, reason: MADRID.reason}],
            })
        ).toEqual([{election_id: MADRID.election_id, election_name: null, reason: MADRID.reason}])
    })

    it("finds nothing without annotations", () => {
        expect(skippedElectionsFromAnnotations(undefined)).toEqual([])
        expect(skippedElectionsFromAnnotations(null)).toEqual([])
        expect(skippedElectionsFromAnnotations({})).toEqual([])
    })

    it("finds nothing in annotations that aren't an object", () => {
        expect(skippedElectionsFromAnnotations("skipped_elections")).toEqual([])
        expect(skippedElectionsFromAnnotations(7)).toEqual([])
        expect(skippedElectionsFromAnnotations([MADRID])).toEqual([])
    })

    it("finds nothing when the skipped elections aren't a list", () => {
        expect(skippedElectionsFromAnnotations({skipped_elections: MADRID})).toEqual([])
        expect(skippedElectionsFromAnnotations({skipped_elections: "Madrid Post"})).toEqual([])
        expect(skippedElectionsFromAnnotations({skipped_elections: null})).toEqual([])
    })

    it("ignores entries without an election id or a reason", () => {
        expect(
            skippedElectionsFromAnnotations({
                skipped_elections: [
                    null,
                    "Madrid Post",
                    {election_name: "Rome Post", reason: "keys-ceremony-missing"},
                    {
                        election_id: "33333333-3333-4333-8333-333333333333",
                        election_name: "Rome Post",
                    },
                    {election_id: 4, reason: "keys-ceremony-missing"},
                    {election_id: "", reason: "keys-ceremony-missing"},
                    {election_id: "33333333-3333-4333-8333-333333333334", reason: ""},
                    {election_id: "33333333-3333-4333-8333-333333333335", reason: ["missing"]},
                    LISBON,
                ],
            })
        ).toEqual([LISBON])
    })

    it("names an election whose name isn't text by its id", () => {
        expect(
            skippedElectionsFromAnnotations({skipped_elections: [{...MADRID, election_name: 12}]})
        ).toEqual([{...MADRID, election_name: null}])
    })
})

describe("parseSkippedElections", () => {
    it("reads the skipped elections Generate returns", () => {
        expect(parseSkippedElections([MADRID, {...LISBON, election_name: null}])).toEqual([
            MADRID,
            {...LISBON, election_name: null},
        ])
    })

    it("finds nothing when Generate returns none", () => {
        expect(parseSkippedElections(undefined)).toEqual([])
        expect(parseSkippedElections(null)).toEqual([])
        expect(parseSkippedElections([])).toEqual([])
    })
})
