// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {EAdminPreviewKind, type AdminTallyDocument} from "./protocol"
import {tablesOf} from "./tables"

const TENANT = "tenant"
const scope = {tenant_id: TENANT, election_event_id: "event"}

/** A tally without the event's rows: its areas are named only by the election-area results. */
const tally: AdminTallyDocument = {
    version: 1,
    tenantId: TENANT,
    electionEventId: "event",
    tallySession: {...scope, id: "t1", election_ids: ["e1"]},
    executions: [{...scope, id: "x1", created_at: "2026-01-01", results_event_id: "r1"}],
    results: {
        elections: [],
        contests: [
            {...scope, id: "rc", results_event_id: "r1", contest_id: "c1", election_id: "e1"},
        ],
        candidates: [],
        areas: [
            {...scope, id: "ra1", results_event_id: "r1", area_id: "a1", name: "North"},
            {...scope, id: "ra2", results_event_id: "r1", area_id: "a2", name: "South"},
        ],
        // The area-contest results name the areas they count, not what the areas are called.
        areaContests: [
            {...scope, id: "rac1", results_event_id: "r1", area_id: "a1", contest_id: "c1"},
            {...scope, id: "rac2", results_event_id: "r1", area_id: "a2", contest_id: "c1"},
            {...scope, id: "rac3", results_event_id: "r1", area_id: "a3", contest_id: "c1"},
        ],
        areaCandidates: [],
    },
}

test("without the event's rows, each area keeps the name its election-area results give it", () => {
    const tables = tablesOf({kind: EAdminPreviewKind.TALLY, data: tally})
    expect(tables.sequent_backend_area.map(({id, name}) => [id, name])).toEqual([
        ["a1", "North"],
        ["a2", "South"],
        // An area only the area-contest results name has no name to show.
        ["a3", null],
    ])
})
