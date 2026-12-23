// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {missingLabels, preflightGaps, preflightRoles, readinessFailure} from "./readinessPreflight"

const gap = (event: string, label: string) => ({
    event,
    event_id: "event-" + event,
    election_id: "election-" + label,
    permission_label: label,
})

describe("preflightGaps", () => {
    it("reads the elections the check would refuse", () => {
        const gaps = preflightGaps({
            preflight: true,
            unreachable: [gap("tested", "ROME-TEST"), gap("official", "ROME")],
        })
        expect(gaps?.map((g) => [g.event, g.permission_label])).toEqual([
            ["tested", "ROME-TEST"],
            ["official", "ROME"],
        ])
        expect(missingLabels(gaps!)).toEqual(["ROME", "ROME-TEST"])
    })

    it("reads an empty list as a check that may run", () => {
        expect(preflightGaps({preflight: true, unreachable: []})).toEqual([])
    })

    it("never reads a report or a malformed answer as a pre-flight", () => {
        expect(preflightGaps({passed: true, checks: []})).toBeNull()
        expect(preflightGaps(null)).toBeNull()
        expect(preflightGaps({preflight: true, unreachable: [gap("other", "ROME")]})).toBeNull()
        expect(preflightGaps({preflight: true, unreachable: [gap("tested", "")]})).toBeNull()
    })
})

describe("preflightRoles", () => {
    const answer = (roles: unknown) => ({preflight: true, unreachable: [], roles})

    it("reads each event's signed companion role", () => {
        expect(preflightRoles(answer({official: null, tested: "ert"}))).toEqual({
            official: null,
            tested: "ert",
        })
        expect(preflightRoles(answer({official: "ert", tested: "final-test"}))).toEqual({
            official: "ert",
            tested: "final-test",
        })
    })

    it("never reads missing, partial or unknown roles as 'not a companion'", () => {
        // An older server sends no roles at all.
        expect(preflightRoles({preflight: true, unreachable: []})).toBeNull()
        expect(preflightRoles(answer({tested: "ert"}))).toBeNull()
        expect(preflightRoles(answer({official: null, tested: "stl"}))).toBeNull()
        expect(preflightRoles(answer({official: null, tested: "-ert"}))).toBeNull()
        expect(preflightRoles({passed: true, roles: {official: null, tested: null}})).toBeNull()
        expect(preflightRoles(null)).toBeNull()
    })
})

describe("readinessFailure", () => {
    it("says plainly which labels a permission-label 403 lacks", () => {
        expect(
            readinessFailure([
                {
                    message: "Election outside the user's permission labels: ROME, ROME-TEST",
                    extensions: {code: "readiness-outside-permission-labels"},
                },
            ])
        ).toEqual({kind: "labels", labels: ["ROME", "ROME-TEST"]})
        // An older server: the bare message, no code.
        expect(
            readinessFailure([{message: "Election outside the user's permission labels"}])
        ).toEqual({kind: "labels", labels: []})
    })

    it("reads other refusals before any write as refused", () => {
        for (const code of ["Unauthorized", "InvalidReadinessCheck", "ElectionEventNotFound"]) {
            expect(readinessFailure([{message: "no", extensions: {code}}])).toEqual({
                kind: "refused",
            })
        }
    })

    it("keeps the ambiguous message for network, 5xx and unknown failures", () => {
        expect(readinessFailure(undefined)).toEqual({kind: "ambiguous"})
        expect(readinessFailure([])).toEqual({kind: "ambiguous"})
        expect(
            readinessFailure([
                {
                    message:
                        "Readiness check could not be completed: every check passed but the signed entry could not be confirmed",
                    extensions: {code: "InternalServerError"},
                },
            ])
        ).toEqual({kind: "ambiguous"})
        expect(
            readinessFailure([{message: "http exception", extensions: {code: "unexpected"}}])
        ).toEqual({kind: "ambiguous"})
    })
})
