// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {strict as assert} from "node:assert"
import {execFileSync, spawnSync} from "node:child_process"
import {accessSync, constants, mkdtempSync, readFileSync, rmSync, writeFileSync} from "node:fs"
import {tmpdir} from "node:os"
import {join} from "node:path"
import {test} from "node:test"
import {fileURLToPath} from "node:url"
import {randomElectionReplay, replayCommand, runLane, shellQuote, testPattern} from "./replay.mjs"

// A built step-robot for the tests that run it: STEP_E2E_STEP_ROBOT, else this checkout's.
const checkout = fileURLToPath(new URL("../..", import.meta.url))
function builtStepRobot() {
    for (const candidate of [process.env.STEP_E2E_STEP_ROBOT, join(checkout, "packages/rust-local-target/debug/step-robot")]) {
        try {
            if (candidate) {
                accessSync(candidate, constants.X_OK)
                return candidate
            }
        } catch {
            // Not built here.
        }
    }
    return null
}

// With STEP_E2E_REQUIRE_TOOLS=1 (the robot-election workflow, which builds it before these
// tests) a missing step-robot is an error, not a skip: a skip there would hide that they never ran.
const NEEDS_STEP_ROBOT = process.env.STEP_E2E_REQUIRE_TOOLS === "1" ? false : !builtStepRobot() && "needs a built step-robot"
function requiredStepRobot() {
    const robot = builtStepRobot()
    assert.ok(robot, "no built step-robot: set STEP_E2E_STEP_ROBOT, or build packages/rust-local-target/debug/step-robot")
    return robot
}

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

test("a run named like an object's own property has no lane by that name", () => {
    for (const name of ["constructor", "__proto__", "toString", "hasOwnProperty"]) {
        assert.equal(runLane(run({}, name), {tags: []}), null)
        assert.equal(replayCommand({name: "A", tags: []}, run({Product: "ovcs"}, name)), null)
    }
})

test("the test name is a pattern that matches only itself: *, ? and [ are not wildcards", () => {
    assert.equal(testPattern("Plain name"), "Plain name")
    assert.equal(testPattern("Star * and Q? and [a] class"), "Star [*] and Q[?] and [[]a] class")
    const replay = replayCommand({name: "Votes for [x] *", tags: ["lane-stack"]}, run({Product: "ovcs", Lane: "stack"}))
    assert.equal(replay.command, "scripts/e2e/run-battery.sh --lanes stack --test 'Votes for [[]x] [*]'")
})

test("step-robot selects exactly the named test with the escaped pattern", {skip: NEEDS_STEP_ROBOT}, () => {
    const robot = requiredStepRobot()
    const work = mkdtempSync(join(tmpdir(), "explorer-pattern-"))
    try {
        const names = ["Star * here", "Star X here", "Bracket [a] case", "Bracket a case", "Q? mark", "QX mark"]
        const suite = join(work, "names.robot")
        writeFileSync(suite, "*** Test Cases ***\n" + names.map(name => name + "\n    No Operation\n").join(""))
        for (const name of names) {
            const output = join(work, "out.xml")
            execFileSync(robot, ["--dryrun", "--output", output, "--log", "NONE", "--report", "NONE", "--console", "none",
                "--test", testPattern(name), suite], {stdio: "ignore"})
            const selected = [...readFileSync(output, "utf8").matchAll(/<test id="[^"]*" name="([^"]+)"/g)].map(match => match[1])
            assert.deepEqual(selected, [name], name)
        }
    } finally {
        rmSync(work, {recursive: true, force: true})
    }
})

test("a random election's replay is rebuilt from its seed, lane and the run's product, never its own text", () => {
    const record = {seed: "42", lane: "core", test: "x", replay: "scripts/e2e/run-battery.sh --seed 42\nrm -rf ~"}
    assert.equal(randomElectionReplay(record, run({Product: "ovcs"})),
        "scripts/e2e/run-battery.sh --lanes core --paths tally/random_elections.robot --seed 42 " +
        "--test 'Velvet counts the random election of RANDOM_SEED as the reference does'")
    assert.equal(randomElectionReplay({...record, lane: "stack"}, run({Product: "release-10.1"})),
        "scripts/e2e/run.sh --suite robot --lanes stack --paths tally/random_election_stack.robot --seed 42 " +
        "--test 'The stack stores the results of the random election of RANDOM_SEED as the reference counts them'")
    for (const [bad, from] of [[{...record, lane: "browser"}, run({Product: "ovcs"})], [{...record, lane: "constructor"}, run({Product: "ovcs"})],
        [{...record, lane: undefined}, run({Product: "ovcs"})], [{...record, seed: "1; reboot"}, run({Product: "ovcs"})],
        [record, run({})], [record, run({Product: "ovcs-9"})]]) {
        assert.equal(randomElectionReplay(bad, from), null)
    }
    // The page shows only the rebuilt command.
    const panels = readFileSync(new URL("./panels.js", import.meta.url), "utf8")
    assert.doesNotMatch(panels, /record\.replay/)
    assert.match(panels, /Replay\.randomElectionReplay\(record, report\.runs\[test\.run\]\)/)
})

// The replay of a browser case outside the pr set, run as its dry run on this checkout's line:
// it must select the case (and a name no case has must fail). Needs a built step-robot.
test("a browser replay selects its case on this checkout's line", {skip: NEEDS_STEP_ROBOT}, () => {
    const robot = requiredStepRobot()
    const product = readFileSync(join(checkout, "scripts/e2e/product"), "utf8").trim()
    const work = mkdtempSync(join(tmpdir(), "explorer-replay-"))
    try {
        const exclusion = execFileSync(robot, ["product", "--exclude"], {cwd: checkout, encoding: "utf8"}).trim()
        execFileSync(robot, ["--dryrun", "--output", join(work, "browser.xml"), "--log", "NONE", "--report", "NONE",
            "--console", "none", "--include", "lane-browser", "--exclude", "pr", "--exclude", exclusion,
            "scripts/e2e/robot/battery"], {cwd: checkout, stdio: "ignore"})
        const name = /<test id="[^"]*" name="([^"]+)"/.exec(readFileSync(join(work, "browser.xml"), "utf8"))[1]
            .replaceAll("&apos;", "'").replaceAll("&quot;", '"').replaceAll("&lt;", "<").replaceAll("&gt;", ">").replaceAll("&amp;", "&")
        const dryRun = testName => {
            const replay = replayCommand({name: testName, tags: ["lane-browser"]}, run({Product: product, Lane: "browser"}))
            assert.match(replay.command, / --nightly$/)
            return spawnSync("sh", ["-c", replay.command + " --dry-run-only"], {cwd: checkout, encoding: "utf8",
                env: {...process.env, STEP_E2E_STEP_ROBOT: robot, STEP_E2E_OUTPUT_DIR: join(work, "out")}})
        }
        const found = dryRun(name)
        assert.equal(found.status, 0, found.stderr)
        const missing = dryRun("No case of the battery has this name")
        assert.notEqual(missing.status, 0)
        assert.match(missing.stderr, /selected no case/)
    } finally {
        rmSync(work, {recursive: true, force: true})
    }
})
