// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {strict as assert} from "node:assert"
import {readFile} from "node:fs/promises"
import {test} from "node:test"
import {ballotOutline, embedFor, eventOutline, readReply, tallyOutline, viewMessage} from "./views.mjs"

const fixture = async name => JSON.parse(await readFile(new URL("fixtures/" + name, import.meta.url), "utf8"))

test("each view kind goes to its embed with that embed's protocol", async () => {
    assert.equal(embedFor("voter-ballot").path, "embeds/voter/embed.html")
    assert.equal(embedFor("admin-tally").path, "embeds/admin/embed.html")
    assert.equal(embedFor("other"), null)
    const ballot = await fixture("voter-preview.json")
    const show = viewMessage("voter-ballot", ballot)
    assert.deepEqual(Object.keys(show), ["protocol", "version", "type", "document", "areaId", "screen"])
    assert.equal(show.protocol, "sequent.voter-preview")
    assert.equal(show.version, 2)
    assert.equal(show.areaId, ballot.ballot_styles[0].area_id)
    assert.equal(viewMessage("voter-ballot", {document: ballot, areaId: "other", language: "es"}).language, "es")
    assert.equal(viewMessage("voter-ballot", {ballot_styles: []}), null, "no area to show")
    const event = await fixture("admin-event.json")
    assert.deepEqual(viewMessage("admin-event", event), {protocol: "sequent.admin-preview", version: 1, kind: "event", data: event})
    assert.equal(viewMessage("admin-tally", event).kind, "tally")
    assert.equal(viewMessage("admin-event", [1]), null)
})

test("only the view's own protocol is read from an embed's replies", () => {
    assert.deepEqual(readReply("admin-event", {protocol: "sequent.admin-preview", version: 1, type: "ready"}), {state: "ready", detail: ""})
    assert.deepEqual(readReply("admin-event", {protocol: "sequent.admin-preview", version: 1, type: "error", detail: "no contests"}),
        {state: "error", detail: "no contests"})
    assert.deepEqual(readReply("voter-ballot", {protocol: "sequent.voter-preview", version: 2, type: "failed", issues: ["areaId: x"]}),
        {state: "error", detail: '["areaId: x"]'})
    assert.equal(readReply("voter-ballot", {protocol: "sequent.voter-preview", version: 2, type: "shown", path: "/x"}).state, "rendered")
    assert.equal(readReply("admin-event", {protocol: "sequent.voter-preview", version: 2, type: "ready"}), null)
    assert.equal(readReply("admin-event", {protocol: "sequent.admin-preview", version: 1, type: "progress"}), null)
    assert.equal(readReply("admin-event", "ready"), null)
    assert.match(readReply("admin-event", {protocol: "sequent.admin-preview", version: 3, type: "ready"}).detail, /version 3/)
})

test("without the embed, the event, tally and ballot read as outlines", async () => {
    const event = await fixture("admin-event.json")
    assert.deepEqual(eventOutline(event), {
        name: "Town council election",
        elections: [{name: "City council 2026", contests: [{name: "City council", min: 0, max: 2, candidates: ["Alice", "Bob", "Carol"]}]}],
        areas: [{name: "North", contests: ["City council"]}, {name: "South", contests: ["City council"]}],
    })
    const tally = tallyOutline(await fixture("admin-tally.json"), event)
    assert.equal(tally.status, "SUCCESS")
    const [contest] = tally.contests
    assert.equal(contest.name, "City council")
    assert.deepEqual(contest.totals, {census: 6, valid: 5, blank: 0, invalid: 1})
    assert.deepEqual(contest.winners, ["Alice", "Bob"])
    assert.deepEqual(contest.candidates.map(item => [item.name, item.votes, item.position]),
        [["Alice", 3, 1], ["Bob", 1, 2], ["Carol", 1, undefined]])
    assert.deepEqual(contest.areas.map(area => [area.name, area.candidates.map(item => item.votes)]), [["North", [2, 1, 0]], ["South", [1, 1, 0]]])
    // Without the event's names, IDs stand in.
    assert.match(tallyOutline(await fixture("admin-tally.json")).contests[0].candidates[0].name, /^ca000000…$/)
    assert.deepEqual(ballotOutline(await fixture("voter-preview.json")).elections,
        [{name: "City council 2026", contests: [{name: "City council", min: 0, max: 2, candidates: ["Alice", "Bob", "Carol"]}]}])
    // Odd data never throws.
    assert.deepEqual(eventOutline({elections: "x", contests: [null, 3]}), {name: "?", elections: [], areas: []})
    assert.deepEqual(tallyOutline({results: {candidates: [{contest_id: "c", candidate_id: 5}]}}).contests[0].candidates[0].name, "?")
    assert.equal(ballotOutline({}), null)
})
