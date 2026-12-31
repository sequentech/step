// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {strict as assert} from "node:assert"
import {test} from "node:test"
import {applySuggestion, fieldsAndValues, matches, parseQuery, suggest, tagGroup, tagIndex, toggleTag, tokenAt} from "./search.mjs"

const tests = [
    {name: "A voter allowed two ballots", suite: "Stack lane.Access-Family", source: "scripts/e2e/robot/battery/access/access.robot",
        tags: ["family:access", "lane-stack", "layer:service-behaviour", "scope:election", "field:num_allowed_revotes", "nightly"]},
    {name: "Bo marks Mayor invalid", suite: "Core lane.Ballot.Ballot-Meaning", source: "scripts/e2e/robot/battery/ballot/ballot-meaning.robot",
        tags: ["family:ballot-meaning", "lane-core", "layer:core-library", "scope:contest", "field:invalid_vote_policy", "product:ovcs"]},
    {name: "Alice wins the tally", suite: "Stack lane.Tally", source: "scripts/e2e/robot/battery/tally/sheets_stack.robot",
        tags: ["family:tally-rollup", "lane-stack", "layer:tally-behaviour", "scope:tally_sheet", "value:above candidates", "pr"]},
]

test("tags are grouped by family in a fixed order, with their test counts", () => {
    assert.deepEqual(tagGroup("family:access"), {key: "family", prefix: "family:", title: "Families"})
    assert.deepEqual(tagGroup("lane-stack"), {key: "lane", prefix: "lane-", title: "Lanes"})
    assert.deepEqual(tagGroup("shared-event:slates"), {key: "shared-event", prefix: "shared-event:", title: "shared-event"})
    assert.equal(tagGroup("nightly").title, "Other")
    const index = tagIndex(tests)
    assert.deepEqual(index.map(group => group.key), ["family", "lane", "layer", "scope", "field", "product", "value", ""])
    assert.deepEqual(index.find(group => group.key === "lane").tags, [{tag: "lane-core", count: 1}, {tag: "lane-stack", count: 2}])
    assert.deepEqual(index.at(-1).tags.map(item => item.tag), ["nightly", "pr"])
    // A tag listed twice on one test counts it once.
    assert.equal(tagIndex([{tags: ["x", "x"]}])[0].tags[0].count, 1)
})

test("tag:, suite: and file: tokens and plain words all have to match", () => {
    assert.deepEqual(parseQuery('tag:lane-stack  Tag:family:access suite:tally file:sheets alice tag:"value:above candidates" tag:'), {
        tags: ["lane-stack", "family:access", "value:above candidates"], suites: ["tally"], files: ["sheets"], fields: [], values: [],
        words: ["alice"],
    })
    const find = text => tests.filter(item => matches(item, parseQuery(text))).map(item => item.name)
    assert.deepEqual(find("tag:lane-stack"), ["A voter allowed two ballots", "Alice wins the tally"])
    assert.deepEqual(find("tag:lane-stack tag:pr"), ["Alice wins the tally"])
    assert.deepEqual(find("tag:lane"), [], "a tag token is an exact tag")
    assert.deepEqual(find("lane"), tests.map(item => item.name), "a plain word still finds parts of tags")
    assert.deepEqual(find("suite:ballot-meaning mayor"), ["Bo marks Mayor invalid"])
    assert.deepEqual(find("file:access/"), ["A voter allowed two ballots"])
    assert.deepEqual(find('tag:"value:above candidates"'), ["Alice wins the tally"])
    assert.deepEqual(find("unknown:thing"), [])
})

test("suggestions offer tags first, then suites and files, for the word at the caret", () => {
    const offered = suggest("stack", 5, tests)
    assert.equal(offered[0].kind, "tag")
    assert.equal(offered[0].value, "lane-stack")
    assert.ok(!offered.some(item => item.kind === "suite"), "no suite is named stack")
    assert.deepEqual(suggest("tally", 5, tests).filter(item => item.kind === "suite"), [{kind: "suite", value: "Tally", label: "Tally", count: 1}])
    assert.ok(offered.some(item => item.kind === "file" && item.value.endsWith("sheets_stack.robot")))
    // A tag: token offers only tags, prefix matches first.
    const tags = suggest("tag:fam", 7, tests)
    assert.ok(tags.length === 3 && tags.every(item => item.kind === "tag" && item.value.startsWith("family:")))
    assert.deepEqual(suggest("tag:field:inv", 13, tests).map(item => item.value), ["field:invalid_vote_policy"])
    assert.deepEqual(suggest("suite:tal", 9, tests).map(item => item.value), ["Tally"])
    // The caret decides which word is completed; a tag already chosen is not offered again.
    assert.equal(suggest("tag:lane-stack lane", 14, tests).length > 0, true)
    assert.ok(!suggest("tag:lane-stack lane", 19, tests).some(item => item.value === "lane-stack"))
    assert.deepEqual(suggest("", 0, tests), [])
    assert.deepEqual(suggest("alice ", 6, tests), [])
})

test("choosing a suggestion replaces the word being typed with a token", () => {
    assert.deepEqual(applySuggestion("mayor sta", 9, {kind: "tag", value: "lane-stack"}), {text: "mayor tag:lane-stack ", caret: 21})
    assert.deepEqual(applySuggestion("sta mayor", 2, {kind: "tag", value: "lane-stack"}), {text: "tag:lane-stack mayor", caret: 15})
    assert.deepEqual(applySuggestion("tag:val", 7, {kind: "tag", value: "value:above candidates"}),
        {text: 'tag:"value:above candidates" ', caret: 29})
    assert.equal(applySuggestion("suite:tal", 9, {kind: "suite", value: "Tally"}).text, "suite:Tally ")
    assert.deepEqual(tokenAt("a  b", 2), {key: "", value: "", start: 2, end: 2})
})

test("a tag from the index or a test toggles its token in the query", () => {
    assert.equal(toggleTag("", "lane-core"), "tag:lane-core ")
    assert.equal(toggleTag("alice tag:lane-core", "family:access"), "alice tag:lane-core tag:family:access ")
    assert.equal(toggleTag("alice TAG:Lane-Core tally", "lane-core"), "alice tally ")
    assert.equal(toggleTag("tag:lane-core", "lane-core"), "")
})

test("field: and value: find the tests a configuration field or level is covered by, from coverage and from tags", () => {
    const covered = [
        {...tests[0], coverage: [{field: "election.presentation.num_allowed_revotes", value: "2"}]},
        {...tests[1], coverage: [{field: "contest.presentation.invalid_vote_policy", value: "warn"},
            {field: "contest.presentation.blank_vote_policy", value: "Not-Allowed"}]},
        tests[2],
    ]
    const find = text => covered.filter(item => matches(item, parseQuery(text))).map(item => item.name)
    assert.deepEqual(parseQuery('field:contest.x value:"a b" value:'), {tags: [], suites: [], files: [], fields: ["contest.x"],
        values: ["a b"], words: []})
    assert.deepEqual(find("field:contest.presentation.invalid_vote_policy"), ["Bo marks Mayor invalid"])
    assert.deepEqual(find("field:invalid_vote_policy"), ["Bo marks Mayor invalid"], "the bare field name")
    assert.deepEqual(find("field:contest.invalid_vote_policy"), ["Bo marks Mayor invalid"], "scope: and field: tags combined")
    assert.deepEqual(find("field:policy"), [], "a field is matched whole, not by a part of its name")
    assert.deepEqual(find("value:not-allowed"), ["Bo marks Mayor invalid"])
    assert.deepEqual(find('value:"above candidates"'), ["Alice wins the tally"], "a value: tag")
    assert.deepEqual(find("field:blank_vote_policy value:warn"), ["Bo marks Mayor invalid"], "terms of different rows of one test")
    assert.deepEqual(find("field:num_allowed_revotes value:3"), [])
    assert.deepEqual([...fieldsAndValues(tests[1]).fields], ["invalid_vote_policy", "contest.invalid_vote_policy"])
    // Suggestions for a field: or value: token come from the same fields and values.
    assert.deepEqual(suggest("field:blank", 11, covered).map(item => item.value), ["contest.presentation.blank_vote_policy"])
    assert.deepEqual(suggest("value:wa", 8, covered).map(item => [item.kind, item.value]), [["value", "warn"]])
    assert.equal(applySuggestion("field:blank", 11, {kind: "field", value: "contest.presentation.blank_vote_policy"}).text,
        "field:contest.presentation.blank_vote_policy ")
})
