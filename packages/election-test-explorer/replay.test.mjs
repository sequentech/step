// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {strict as assert} from "node:assert"
import {execFileSync} from "node:child_process"
import {test} from "node:test"
import {replayCommand, runLane, shellQuote} from "./replay.mjs"

const run = (metadata, name = "Stack lane") => ({name, metadata})
const story = {name: "Alice's ballot is counted", tags: ["lane-stack"]}
const seeded = {"Background seed": "4711", Lane: "stack", Paths: "tally,portal/cast-dialogs.robot"}

test("OVCS replays with run-battery.sh and the lane, paths, test and seed of the run", () => {
    const replay = replayCommand(story, run({...seeded, Product: "ovcs"}))
    assert.equal(replay.command, "scripts/e2e/run-battery.sh --lanes stack --paths tally,portal/cast-dialogs.robot " +
        "--test 'Alice'\\''s ballot is counted' --seed 4711")
    assert.deepEqual([replay.product, replay.lane, replay.seed], ["ovcs", "stack", "4711"])
})

test("release 10.1 replays with run.sh --suite robot", () => {
    const replay = replayCommand(story, run({...seeded, Product: "release-10.1"}))
    assert.equal(replay.command, "scripts/e2e/run.sh --suite robot --lanes stack --paths tally,portal/cast-dialogs.robot " +
        "--test 'Alice'\\''s ballot is counted' --seed 4711")
})

test("the product comes from the collector when the run's metadata predates it", () => {
    assert.match(replayCommand(story, {...run({"Background seed": "1"}), product: "release-10.1"}).command, /^scripts\/e2e\/run\.sh --suite robot --lanes stack /)
    assert.equal(replayCommand(story, run({"Background seed": "1"})), null)
    assert.equal(replayCommand(story, run({Product: "ovcs-9"})), null)
})

test("the lane comes from the metadata, else the lane suite's name, else the lane tag", () => {
    assert.equal(runLane(run({Lane: "browser"}, "Stack lane"), story), "browser")
    assert.equal(runLane(run({}, "Core lane"), story), "core")
    assert.equal(runLane(run({}, "Plurality"), story), "plurality")
    assert.equal(runLane(run({}, "Something"), {tags: ["lane-browser"]}), "browser")
    assert.equal(runLane(run({Lane: "moon"}, "Something"), {tags: ["lane-core", "lane-stack"]}), null)
})

test("browser cases outside the pr set, credential-issuer cases and a larger electorate get what their run had", () => {
    const browser = replayCommand({name: "B", tags: ["lane-browser", "needs-credential-issuer"]},
        run({Product: "ovcs", Lane: "browser", "Background seed": "1"}))
    assert.equal(browser.command, "STEP_E2E_CREDENTIAL_ISSUER=test scripts/e2e/run-battery.sh --lanes browser --test 'B' --seed 1 --nightly")
    // release/10.1's runner has no credential-issuer switch.
    assert.equal(replayCommand({name: "B", tags: ["lane-browser", "needs-credential-issuer", "pr"]},
        run({Product: "release-10.1", Lane: "browser"})).command, "scripts/e2e/run.sh --suite robot --lanes browser --test 'B'")
    const pr = replayCommand({name: "B", tags: ["lane-browser", "pr"]}, run({Product: "ovcs", Lane: "browser"}))
    assert.equal(pr.command, "scripts/e2e/run-battery.sh --lanes browser --test 'B'")
    // The plurality lane runs plurality.robot whatever the paths.
    const plurality = replayCommand({name: "P", tags: []}, run({Product: "release-10.1", Lane: "plurality", Paths: "tally",
        Electorate: "1000", "Background seed": "2"}, "Plurality"))
    assert.equal(plurality.command, "STEP_ROBOT_ELECTORATE=1000 scripts/e2e/run.sh --suite robot --lanes plurality --test 'P' --seed 2")
    assert.doesNotMatch(replayCommand({name: "P", tags: []}, run({Product: "ovcs", Electorate: "5"}, "Plurality")).command, /ELECTORATE/)
})

test("metadata that is not a path, seed or electorate never reaches the command", () => {
    const replay = replayCommand(story, run({Product: "ovcs", Lane: "stack", Paths: "../../etc;rm -rf /", "Background seed": "1; reboot",
        Electorate: "$(id)"}))
    assert.equal(replay.command, "scripts/e2e/run-battery.sh --lanes stack --test 'Alice'\\''s ballot is counted'")
    assert.equal(replay.seed, null)
    assert.doesNotMatch(replayCommand(story, run({Product: "ovcs", Lane: "stack", Paths: "tally/../.."})).command, /--paths/)
})

test("a quoted test name reaches the shell as one argument, whatever it holds", () => {
    for (const name of ["It's $HOME `id` \"x\" \\ $(reboot)", "a\nb", "*?[x]"]) {
        const echoed = execFileSync("sh", ["-c", "printf %s " + shellQuote(name)], {encoding: "utf8"})
        assert.equal(echoed, name)
    }
})
