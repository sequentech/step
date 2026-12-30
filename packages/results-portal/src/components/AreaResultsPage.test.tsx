// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {describe, expect, it, jest} from "@jest/globals"
import {renderToStaticMarkup} from "react-dom/server"
import {MemoryRouter} from "react-router-dom"
import {
    EMPTY_RESULTS_DATASET,
    ResultsAreaLookup,
    ResultsManifest,
    ResultsSqliteDataset,
} from "@/types/results"

const EVENT_TEXTS: Record<string, string> = {
    "resultsPortal.download.fileName": "results",
    "resultsPortal.areaLookup.contestType.mayor": "Mayors",
}

jest.mock("react-i18next", () => ({
    useTranslation: () => ({
        t: (key: string, options?: {defaultValue?: string}) =>
            EVENT_TEXTS[key] ?? options?.defaultValue ?? key.split(".").pop(),
        i18n: {language: "en"},
    }),
}))

jest.mock("@sequentech/ui-core", () => ({
    NumberFormatProvider: ({children}: React.PropsWithChildren) => children,
}))

jest.mock("@sequentech/ui-essentials", () => ({Loader: () => "loading"}))

jest.mock("@/providers/SettingsContextProvider", () => ({
    useSettings: () => ({globalSettings: {PUBLIC_BUCKET_URL: "https://files.example/"}}),
}))

const mockFiles: Record<string, unknown> = {
    "areas-north.json": [
        ["north", null, "North"],
        ["town", 0, "Town"],
    ],
    "areas-south.json": [["south", null, "South"]],
    "results-north-0.json": {
        contest: [
            {id: "governor-of-north", type: "governor"},
            {id: "mayor-of-town", type: "mayor"},
            {id: "referendum"},
        ],
        results_area_contest: ["governor-of-north", "mayor-of-town", "referendum"].map(
            (contestId) => ({election_id: "election", contest_id: contestId, area_id: "town"})
        ),
    },
    "results-south-0.json": {contest: [], results_area_contest: []},
}

const mockDownloads: string[] = []

jest.mock("@/hooks/useJson", () => ({
    useJson: (url?: string) => ({url, data: url && mockFiles[url.split("/").pop() ?? ""]}),
    fetchJson: async (url: string) => {
        mockDownloads.push(url)
        return {
            contest: [
                {id: "governor-of-north", type: "governor"},
                {id: "mayor", type: "mayor"},
            ],
        }
    },
}))

interface MockTable {
    dataset: ResultsSqliteDataset
    areas?: Array<{id: string}>
}

jest.mock("@/services/resultsFile", () => ({
    resultsTable: ({dataset, areas}: MockTable) => ({
        contests: dataset.contest.map(({id}) => id),
        areas: areas?.map(({id}) => id),
    }),
}))

const mockDownload: {fileName?: string; readTable?: () => Promise<unknown>} = {}

jest.mock("./ResultsDownload", () => ({
    ResultsDownload: (props: typeof mockDownload) => {
        Object.assign(mockDownload, props)
        return null
    },
}))

jest.mock("@/services/resultsOrdering", () => ({
    getElectionEventPresentation: () => undefined,
    orderResultElectionIds: (manifest: ResultsManifest) => manifest.election_ids,
    orderResultContestIds: (manifest: ResultsManifest) =>
        manifest.contests.map((contest) => contest.contest_id),
}))

jest.mock("./ResultsPageHeader", () => ({ResultsPageHeader: () => null}))

jest.mock("./ResultsPanels", () => ({
    ContestPanel: ({contestId}: {contestId: string}) => <p>{contestId}</p>,
    ElectionPanel: () => null,
}))

jest.mock("./AreaPicker", () => ({
    AreaPicker: ({roots}: {roots: Array<{label: string}>}) => (
        <ul>{roots.map(({label}) => `[${label}]`)}</ul>
    ),
}))

import {AreaResultsPage} from "./AreaResultsPage"

const manifest = {
    election_event_id: "event",
    election_ids: ["election"],
    contests: [],
} as unknown as ResultsManifest

const render = (
    address: string,
    contestTypes: string[] | null = ["governor", "mayor"],
    settings: Partial<ResultsAreaLookup> = {}
) => {
    const lookup: ResultsAreaLookup = {
        public_path: "results/v1-areas",
        first_level: 1,
        roots: [
            {id: "north", label: "North", contest_types: contestTypes ?? undefined},
            {id: "south", label: "South", contest_types: contestTypes?.slice(0, 1)},
        ],
        areas_per_results_file: 32,
        contest_types: contestTypes ?? undefined,
        dataset: {},
        ...settings,
    }
    const html = renderToStaticMarkup(
        <MemoryRouter initialEntries={[`/event${address}`]}>
            <AreaResultsPage
                manifest={manifest}
                lookup={lookup}
                dataset={{...EMPTY_RESULTS_DATASET, ...lookup.dataset}}
                onFileMissing={async () => undefined}
            />
        </MemoryRouter>
    )
    const buttons = Array.from(html.matchAll(/<button([^>]*)>([^<]*)/g))

    return {
        types: buttons.map(([, , text]) => text).filter((text) => !/thisArea|wholeC/.test(text)),
        chosen: buttons
            .filter(([, attributes]) => attributes.includes('aria-pressed="true"'))
            .map(([, , text]) => text)[0],
        disabled: buttons
            .filter(([, attributes]) => attributes.includes('disabled=""'))
            .map(([, , text]) => text),
        firstAreas: Array.from(html.matchAll(/\[(\w+)\]/g), ([, label]) => label),
        contests: Array.from(html.matchAll(/<p>([^<]*)/g), ([, contest]) => contest),
        messages: Array.from(
            html.matchAll(/seq-results-page__(?:invitation|empty)[^>]*>([^<]*)/g),
            ([, message]) => message
        ),
    }
}

describe("AreaResultsPage", () => {
    it.each([[null], [[]], [["mayor"]]])("has no filter when the types are %j", (contestTypes) => {
        expect(render("", contestTypes).types).toEqual([])
    })

    it("offers every type, with the event's own name if it has one", () => {
        const page = render("")

        expect(page.types).toEqual(["allContestTypes", "governor", "Mayors"])
        expect(page.chosen).toBe("allContestTypes")
        expect(page.firstAreas).toEqual(["North", "South"])
    })

    it("only shows the contests of the chosen type", () => {
        const contests = (type: string) => render(`?root=north&area=town${type}`).contests

        expect(contests("&type=mayor")).toEqual(["mayor-of-town"])
        expect(contests("&type=governor")).toEqual(["governor-of-north"])
        expect(contests("")).toEqual(["governor-of-north", "mayor-of-town", "referendum"])
        expect(contests("&type=unknown")).toEqual(contests(""))
    })

    it("only offers the first areas that have contests of the chosen type", () => {
        const page = render("?type=mayor")

        expect(page.chosen).toBe("Mayors")
        expect(page.firstAreas).toEqual(["North"])
    })

    it.each([
        // Every contest, or those of the chosen type.
        ["", "results", ["contests"], ["governor-of-north", "mayor"], undefined],
        ["?type=mayor", "results - Mayors", ["contests"], ["mayor"], undefined],
        // The areas inside the chosen one, from their own file.
        [
            "?root=north&area=north&type=mayor",
            "results - Mayors - North",
            ["download-north"],
            ["mayor"],
            ["north", "town"],
        ],
        // One without others inside is already on the page.
        [
            "?root=north&area=town",
            "results - North - Town",
            [],
            ["governor-of-north", "mayor-of-town", "referendum"],
            ["town"],
        ],
    ])(
        "lets visitors download the results of %j",
        async (address, name, files, contests, areas) => {
            mockDownloads.length = 0
            render(address)

            expect(await mockDownload.readTable?.()).toEqual({contests, areas})
            expect(mockDownload.fileName).toBe(name)
            expect(mockDownloads).toEqual(
                files.map((file) => `https://files.example/results/v1-areas/${file}.json`)
            )
        }
    )

    it("doesn't offer the types that the chosen first area doesn't have", () => {
        expect(render("?root=south&area=south").disabled).toEqual(["Mayors"])
        expect(render("?root=north&area=north").disabled).toEqual([])
    })

    describe("when visitors have to choose a type", () => {
        const renderRequired = (address: string, contestTypes?: string[]) =>
            render(address, contestTypes, {
                contest_type_filter: "required",
                dataset: {
                    contest: [{id: "president", type: "governor"}],
                    results_contest: [{election_id: "election", contest_id: "president"}],
                },
            })

        it.each(["", "?type=unknown", "?root=north&area=north", "?root=north&area=town"])(
            "asks for one instead of showing every contest of %j",
            (address) => {
                expect(renderRequired(address)).toMatchObject({
                    types: ["governor", "Mayors"],
                    chosen: undefined,
                    contests: [],
                    messages: ["chooseContestType"],
                })
            }
        )

        it("shows the contests of the chosen one", () => {
            expect(renderRequired("?type=governor")).toMatchObject({
                chosen: "governor",
                contests: ["president"],
                messages: ["invitation"],
            })
            expect(renderRequired("?root=north&area=town&type=mayor")).toMatchObject({
                chosen: "Mayors",
                contests: ["mayor-of-town"],
                messages: [],
            })
        })

        it("doesn't ask for it when there is only one", () => {
            expect(renderRequired("?root=north&area=town", ["mayor"])).toMatchObject({
                types: [],
                contests: ["governor-of-north", "mayor-of-town", "referendum"],
                messages: [],
            })
        })

        it("lets them download every contest without choosing one", async () => {
            renderRequired("?root=north&area=town")

            expect(await mockDownload.readTable?.()).toEqual({
                contests: ["governor-of-north", "mayor-of-town", "referendum"],
                areas: ["town"],
            })
        })
    })
})
