// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import test from "node:test";

const workflow = readFileSync(new URL("../workflows/robot-election.yml", import.meta.url), "utf8");
const script = workflow.split("        run: |\n")[1].replace(/^          /gm, "");

// Execute the real routing shell with no token and no network.
function run(event, cron, target, product, missing = "") {
    const stub = `gh() {
        case "$*" in
            *" --method GET "*)
                if [[ -n "$MISSING" && "$*" == *"$MISSING"* ]]; then return 1; fi
                if [[ "$*" == *"scripts/e2e/product"* ]]; then echo "$PRODUCT"; fi
                ;;
            *" --method POST "*) echo "POST $*" ;;
            *) return 1 ;;
        esac
    }`;
    return spawnSync("bash", ["-eo", "pipefail", "-c", stub + "\n" + script], {
        encoding: "utf8",
        env: {
            PATH: "/bin:/usr/bin",
            GITHUB_REPOSITORY: "sequentech/step",
            GITHUB_EVENT_NAME: event,
            GITHUB_REF: "refs/heads/main",
            CRON: cron,
            TARGET: target,
            PRODUCT: product,
            MISSING: missing,
        },
    });
}

test("only upstream main may dispatch, without checking out a PR", () => {
    assert.match(workflow, /github.repository == 'sequentech\/step' && github.ref == 'refs\/heads\/main'/);
    assert.doesNotMatch(workflow, /pull_request|actions\/checkout|secrets\.|^  push:/m);
});

for (const [cron, ref, product] of [
    ["17 2 * * *", "release/10.1", "release-10.1"],
    ["17 3 * * *", "ovcs", "ovcs"],
]) {
    test("scheduled and explicit " + ref, () => {
        assert.ok(workflow.includes("cron: '" + cron + "'"));
        for (const result of [
            run("schedule", cron, "", product),
            run("workflow_dispatch", "", ref, product),
        ]) {
            assert.equal(result.status, 0, result.stderr);
            assert.deepEqual(result.stdout.split("\n").filter(line => line.startsWith("POST ")), [
                "POST api --method POST repos/sequentech/step/actions/workflows/robot-election.yml/dispatches" +
                " -f ref=" + ref + " -f inputs[nightly]=true -f inputs[browser_set]=all",
            ]);
        }
    });
}

test("fail closed on unrecognized events, missing suites and mismatched products", () => {
    for (const args of [
        ["push", "", "ovcs", "ovcs"],
        ["schedule", "17 4 * * *", "", "ovcs"],
        ["schedule", "", "ovcs", "ovcs"],
        ["workflow_dispatch", "", "", "ovcs"],
        ["workflow_dispatch", "", "release/9.0", "release-10.1"],
        ["workflow_dispatch", "", "main", "ovcs"],
        ["workflow_dispatch", "", "feature", "ovcs"],
        ["workflow_dispatch", "", "ovcs", "release-10.1"],
        ["workflow_dispatch", "", "ovcs", "ovcs", "Cargo.lock"],
        ["workflow_dispatch", "", "ovcs", "ovcs", "robot-election.yml"],
        ["workflow_dispatch", "", "ovcs", "ovcs", "robot/battery"],
    ]) {
        const result = run(...args);
        assert.notEqual(result.status, 0, args.join(" "));
        assert.doesNotMatch(result.stdout, /^POST /m);
    }
});
