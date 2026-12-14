// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import assert from "node:assert/strict"
import {test} from "node:test"
import {summarize} from "./summary.mjs"

test("shows all scenarios and expected versus actual on the workflow page", () => {
    const summary = summarize([
        {title: "Council election", status: "failed", steps: [
            {title: "Vote", status: "failed", detail: "Receipt signature", expected: "64 bytes", actual: "JSON string"},
            {title: "Tally", status: "pending"},
        ]},
        {title: "Revote limit", status: "passed", steps: [{title: "Publish", status: "passed"}]},
    ])
    assert.match(summary, /2 scenarios recorded/)
    assert.match(summary, /\| Tally \| Not reached \|/)
    assert.match(summary, /\*\*Why:\*\* Receipt signature/)
    assert.match(summary, /\*\*Expected:\*\* 64 bytes/)
    assert.match(summary, /\*\*Actual:\*\* JSON string/)
    assert.match(summary, /Revote limit · Passed/)
})

test("keeps links, mentions, HTML and table delimiters from becoming Markdown", () => {
    const summary = summarize([{title: "<img> @team", status: "failed",
        steps: [{title: "Vote | cast", status: "failed", detail: "[x](https://example.org)\n#new"}]}])
    assert.doesNotMatch(summary, /<img>|@team|\[x\]|\n#new|Vote \| cast/)
    assert.match(summary, /Vote &#124; cast/)
})
