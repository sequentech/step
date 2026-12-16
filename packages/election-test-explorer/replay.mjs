// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

// The local command that runs one test again as its lane ran it: the product's battery
// runner, the lane, the battery paths, the test's name and the background seed. Shared by
// the page (inlined as a classic script, so no imports), the CI summary and the tests.

// The run metadata step-robot writes (packages/step-robot/src/explorer.rs).
export const META = {
    product: "Product",
    lane: "Lane",
    paths: "Paths",
    commit: "Commit",
    runId: "Run id",
    seed: "Background seed",
    electorate: "Electorate",
}
export const PRODUCTS = ["ovcs", "release-10.1"]
export const LANES = ["core", "plurality", "stack", "browser"]
// Each product's battery runner, from the checkout root (step-robot's tools/product.rs), and
// whether it leaves out the cases tagged needs-credential-issuer unless told there is one.
const RUNNERS = {
    ovcs: {command: "scripts/e2e/run-battery.sh", credentialIssuer: true},
    "release-10.1": {command: "scripts/e2e/run.sh --suite robot", credentialIssuer: false},
}
// The lane suites' names, for runs that predate the Lane metadata.
const LANE_NAMES = {"Core lane": "core", Plurality: "plurality", "Stack lane": "stack", "Browser lane": "browser"}
const DEFAULT_ELECTORATE = "5"
const PATHS = /^[A-Za-z0-9_./-]{1,200}(?:,[A-Za-z0-9_./-]{1,200}){0,40}$/
const SEED = /^\d{1,20}$/

/** A word for a POSIX shell, single-quoted. */
export function shellQuote(word) {
    return "'" + word.replaceAll("'", "'\\''") + "'"
}

/** The product a run tested: its Product metadata, else the product the collector derived. */
export function runProduct(run) {
    const named = run?.metadata?.[META.product] || run?.product
    return PRODUCTS.includes(named) ? named : null
}

/** The lane a run is: its Lane metadata, else its suite name, else the test's lane tag. */
export function runLane(run, test) {
    const named = run?.metadata?.[META.lane]
    if (LANES.includes(named)) return named
    const byName = LANE_NAMES[run?.name]
    if (byName) return byName
    const tagged = (test?.tags || []).map(tag => /^lane-([a-z]+)$/.exec(tag)?.[1]).filter(lane => LANES.includes(lane))
    return tagged.length === 1 ? tagged[0] : null
}

/**
 * The replay of `test` from `run`: `{command, product, lane, seed}`, or null when the
 * run does not say enough (an unknown product or lane). The command is one shell line.
 */
export function replayCommand(test, run) {
    const product = runProduct(run)
    const lane = runLane(run, test)
    if (!product || !lane || typeof test?.name !== "string" || !test.name.trim()) return null
    const metadata = run.metadata || {}
    const env = []
    const tags = test.tags || []
    const runner = RUNNERS[product]
    if (runner.credentialIssuer && tags.includes("needs-credential-issuer")) env.push("STEP_E2E_CREDENTIAL_ISSUER=test")
    const electorate = metadata[META.electorate]
    if (lane === "plurality" && SEED.test(electorate || "") && electorate !== DEFAULT_ELECTORATE) {
        env.push("STEP_ROBOT_ELECTORATE=" + electorate)
    }
    const words = [...env, runner.command, "--lanes", lane]
    const paths = metadata[META.paths]
    // The plurality lane runs plurality.robot alone, whatever the paths.
    if (lane !== "plurality" && PATHS.test(paths || "") && !paths.split(/[,/]/).includes("..")) words.push("--paths", paths)
    words.push("--test", shellQuote(test.name))
    const seed = metadata[META.seed]
    if (SEED.test(seed || "")) words.push("--seed", seed)
    // Without --nightly the browser lane runs only the cases tagged pr.
    if (lane === "browser" && !tags.includes("pr")) words.push("--nightly")
    return {command: words.join(" "), product, lane, seed: SEED.test(seed || "") ? seed : null}
}
