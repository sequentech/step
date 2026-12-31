// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {getCompleteElectionIds, isNumericallyComplete} from "./resultsCompleteness"

const fixture = () => {
    const tally: any = {
        annotations: {result_readiness_version: 1},
        id: "tally",
        election_ids: ["one", "two"],
        area_ids: ["a", "b"],
    }
    const execution: any = {
        annotations: {
            result_readiness: {complete_election_ids: ["one", "two"]},
        },
        documents: {sqlite: "db"},
        tally_session_id: "tally",
        results_event_id: "result",
        status: {
            elections_status: [
                {election_id: "one", status: "SUCCESS", progress: 100},
                {election_id: "two", status: "DECRYPTING", progress: 40},
            ],
        },
    }
    const data: any = {
        sqliteDocumentId: "db",
        sequent_backend_results_event: [{id: "result"}],
        sequent_backend_election: [{id: "one"}, {id: "two"}],
        sequent_backend_results_election: [{election_id: "one", results_event_id: "result"}],
    }
    return {tally, execution, data}
}

test("a complete election does not wait for an unrelated incomplete election or PDFs", () => {
    const {tally, execution, data} = fixture()
    tally.annotations = {result_readiness_version: 1, is_post_task_completed: false}
    expect(getCompleteElectionIds(tally, execution, data)).toEqual(["one"])
    tally.annotations.is_post_task_completed = true
    execution.documents = {sqlite: "post-pdf"}
    expect(getCompleteElectionIds(tally, execution, data)).toEqual([])
    data.sqliteDocumentId = "post-pdf"
    expect(getCompleteElectionIds(tally, execution, data)).toEqual(["one"])
})

test("an election is not complete without the server's certificate, even with SUCCESS progress", () => {
    const {tally, execution, data} = fixture()
    execution.annotations.result_readiness.complete_election_ids = ["two"]
    expect(getCompleteElectionIds(tally, execution, data)).toEqual([])
    execution.annotations = {result_readiness: {complete_election_ids: null}}
    expect(getCompleteElectionIds(tally, execution, data)).toEqual([])
    execution.annotations = null
    expect(getCompleteElectionIds(tally, execution, data)).toEqual([])
})

test("all result rows are insufficient while weight batches are still decrypting", () => {
    const {tally, execution, data} = fixture()
    execution.status.elections_status[0] = {
        election_id: "one",
        status: "DECRYPTING",
        progress: 99.9,
    }
    expect(getCompleteElectionIds(tally, execution, data)).toEqual([])
})

test.each(["ERROR", "WAITING", "MIXING"])("%s progress cannot produce final results", (status) => {
    const {tally, execution, data} = fixture()
    execution.status.elections_status[0].status = status
    expect(getCompleteElectionIds(tally, execution, data)).toEqual([])
})

test("a stale execution or snapshot cannot establish completeness", () => {
    const {tally, execution, data} = fixture()
    expect(getCompleteElectionIds(tally, {...execution, tally_session_id: "old"}, data)).toEqual([])
    expect(getCompleteElectionIds(tally, {...execution, results_event_id: "new"}, data)).toEqual([])
    data.sequent_backend_election = [{id: "two"}]
    expect(getCompleteElectionIds(tally, execution, data)).toEqual([])
})

test("loading or missing progress cannot be treated as success", () => {
    const {tally, execution, data} = fixture()
    expect(getCompleteElectionIds(tally, execution, null)).toEqual([])
    expect(getCompleteElectionIds(tally, {...execution, status: {}}, data)).toEqual([])
})

test("a missing SQLite artifact or older loaded document cannot satisfy completeness", () => {
    const {tally, execution, data} = fixture()
    expect(getCompleteElectionIds(tally, {...execution, documents: null}, data)).toEqual([])
    expect(getCompleteElectionIds(tally, execution, {...data, sqliteDocumentId: "old"})).toEqual([])
})

test("an election without area results is complete once the server certifies it", () => {
    const {tally, execution, data} = fixture()
    execution.status.elections_status[1] = {election_id: "two", status: "SUCCESS", progress: 100}
    expect(data.sequent_backend_results_election).toEqual([
        expect.objectContaining({election_id: "one"}),
    ])
    expect(getCompleteElectionIds(tally, execution, data)).toEqual(["one", "two"])
})

test("legacy tallies retain result availability without new completeness restrictions", () => {
    const {tally, execution, data} = fixture()
    delete tally.annotations.result_readiness_version
    delete execution.annotations
    expect(getCompleteElectionIds(tally, execution, data)).toEqual(["one", "two"])
    expect(getCompleteElectionIds(tally, execution, null)).toEqual(["one", "two"])
})

test("empty tallies complete without artifacts only after server finalization", () => {
    const {tally, execution} = fixture()
    tally.election_ids = ["one"]
    tally.is_execution_completed = true
    tally.execution_status = "SUCCESS"
    tally.annotations.is_post_task_completed = true
    execution.results_event_id = null
    execution.documents = null
    expect(getCompleteElectionIds(tally, execution, null)).toEqual(["one"])
    tally.annotations.is_post_task_completed = false
    expect(getCompleteElectionIds(tally, execution, null)).toEqual([])
    tally.annotations.is_post_task_completed = true
    execution.tally_session_id = "old"
    expect(getCompleteElectionIds(tally, execution, null)).toEqual([])
})

test("recount accepts finalized numbers during new-policy report finalization only", () => {
    const tally = {
        execution_status: "IN_PROGRESS",
        is_execution_completed: true,
        annotations: {result_readiness_version: 1},
    }
    expect(isNumericallyComplete(tally)).toBe(true)
    expect(isNumericallyComplete({...tally, annotations: {}})).toBe(false)
    expect(isNumericallyComplete({...tally, is_execution_completed: false})).toBe(false)
    expect(isNumericallyComplete({...tally, execution_status: "CANCELLED"})).toBe(false)
})
