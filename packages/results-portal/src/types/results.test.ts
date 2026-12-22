// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {describe, expect, it} from "@jest/globals"
import {parseResultsManifest} from "./results"

const manifest = (artifacts: unknown) => ({
    schema_version: 1,
    tenant_id: "tenant",
    election_event_id: "event",
    election_ids: ["election"],
    route_scope: "event",
    publication_id: "publication",
    results_event_id: "results",
    version: 1,
    access: "public",
    visibility_scope: "full_event",
    contests: [],
    artifacts,
})

const areaLookup = {
    public_path: "results/v1-areas",
    roots: [],
    areas_per_results_file: 32,
    dataset: {election: [{id: "election"}]},
}

describe("parseResultsManifest", () => {
    it.each([{}, {area_lookup: null}, {area_lookup: areaLookup}])("accepts %j", (artifacts) => {
        expect(parseResultsManifest(manifest(artifacts)).artifacts).toEqual(artifacts)
    })

    it.each([
        {public_path: undefined},
        {roots: undefined},
        {areas_per_results_file: "32"},
        {dataset: undefined},
        {dataset: {election: {}}},
    ])("rejects an area lookup with %j", (change) => {
        expect(() =>
            parseResultsManifest(manifest({area_lookup: {...areaLookup, ...change}}))
        ).toThrow("Invalid results publication manifest")
    })
})
