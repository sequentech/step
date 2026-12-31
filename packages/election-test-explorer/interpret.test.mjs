// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {strict as assert} from "node:assert"
import {test} from "node:test"
import {CATALOG, comparison, failedPath, interpret} from "./interpret.mjs"

// Real failure messages: CI logs of both products, the release/10.1 integration runs and
// the templates the battery's libraries raise (with their values filled in).
const REAL = [
    ["document-missing", "StepCliError: step-cli ('step', 'download-document') failed (exit 1):\nresponse status: 404 Not Found\n" +
        "Failed to download file: <?xml version=\"1.0\" encoding=\"UTF-8\"?><Error><Code>NoSuchKey</Code><Key>tenant-90505c8a/document-1f2/results-77.db</Key></Error>"],
    ["document-missing", "Downloading document 5b1d2c40-aaaa-bbbb-cccc-000000000000 answered HTTP 404"],
    ["browser-timeout", "TimeoutError: Locator.click: Timeout 90000ms exceeded.\nCall log:\n  - waiting for get_by_role(\"tab\", name=\"LANGUAGES\", exact=True)"],
    ["browser-timeout", "TimeoutError: Page.wait_for_url: Timeout 90000ms exceeded.\n=========================== logs ===========================\nwaiting for navigation to \"**/settings\" until \"load\""],
    ["browser-timeout", "The admin portal did not settle after opening the candidate form: open GraphQL requests ['GetElection'], route #/sequent_backend_candidate/1/edit"],
    ["element-count", "The edited form matched 0 forms with a toolbar, not one"],
    ["element-count", "The select for presentation.candidates_order matched 2 comboboxes, not one"],
    ["admin-form-value", "The candidate form shows '' for external_id, not 'ext-42'"],
    ["wrong-refusal", "The refusal does not report 'Error processing election event file: Error inserting candidates': Error! Failed to create election event: " +
        "Import election event task failed\nError: Error processing election event document: Error processing election event file: Error upserting b3 board " +
        "for tenant ID 90505c8a-0000 and election event ID 77357964-0000"],
    ["jwks", "Hasura refused the ivr-service token as invalid-jwt (HTTP 200): its signing key is not yet in the published key set Hasura reads; " +
        "a permission error would say access-denied."],
    ["jwks", "TimeoutError: Timed out after 60s waiting for Hasura to load the new voter realm key (last error: GraphQLError('invalid-jwt'))"],
    ["jwks", "Timed out after 120s waiting for the tenant realm keys in the published JWKS"],
    ["login", "PasswordGrantError: admin-portal password grant for admin@example.test: invalid_grant (Invalid user credentials)"],
    ["hasura-permission", "GraphQLError: [{\"message\": \"check constraint of an insert/update permission has failed\", \"extensions\": " +
        "{\"code\": \"permission-error\", \"path\": \"$.selectionSet.insert_sequent_backend_candidate.args.objects\"}}]"],
    ["hasura-field", "GraphQLError: [{\"message\": \"field 'trustee_event_updates' not found in type: 'query_root'\", \"extensions\": " +
        "{\"code\": \"validation-failed\", \"path\": \"$.selectionSet.trustee_event_updates\"}}]"],
    ["hasura-constraint", "GraphQLError: [{\"message\": \"Uniqueness violation. duplicate key value violates unique constraint \\\"election_type_name_key\\\"\", " +
        "\"extensions\": {\"code\": \"constraint-violation\"}}]"],
    ["hasura-request", "Hasura answered HTTP 502: <html><body>Bad gateway</body></html>"],
    ["ballot-refusal", "Expected a refusal with InsertFailedExceedsAllowedRevotes; Voter 3's ballot was accepted"],
    ["ballot-refusal", "Expected ballot accepted; Voter 2's ballot was refused with CheckStatusFailed: Election 9f0c is NOT_STARTED"],
    ["task-failed", "Error! Failed to create election event: Import election event task failed"],
    ["task-failed", "The tally of Council ended in FAILED. Last observed status was 'FAILED'."],
    ["step-cli", "StepCliError: step-cli ('step', 'publish-ballot') failed (exit 1):\nError! connection reset by peer\n--- end of the output ---"],
    ["keyword-arguments", "Keyword 'BatteryElection.Cast Ballots' expected 2 to 3 arguments, got 1."],
    ["keyword-arguments", "No keyword with name 'The voter casts a blank ballot' found."],
    ["variable-missing", "Variable '${TALLY_SHEET}' not found."],
    ["no-space", "Only 812 MiB free under the run root /tmp/step-e2e (minimum 4096 MiB); the temporary root holds 3021 MiB. Stopping the lane here."],
    ["fatal-stop", "Test execution stopped due to a fatal error."],
    ["missing-tool", "The ballot-audit tool is missing; set STEP_BALLOT_AUDIT_BIN or install it in STEP_E2E_BIN_DIR"],
    ["missing-tool", "FileNotFoundError: [Errno 2] No such file or directory: 'docker'"],
    ["service-down", "container step-robot-10-1-49405415783-1-stack-election-access-ballot-graphql-engine-1 is unhealthy"],
    ["poll-timeout", "TimeoutError: Timed out after 300s waiting for the published ballot box seals. Last observed seals were []."],
    ["robot-timeout", "Test timeout 10 minutes exceeded."],
    ["velvet", "velvet refused the count (exit 2):\nError: the configuration has no contests"],
    ["comparison", "Stored contest presentation.candidates_order: expected 'random', got 'alphabetical'"],
    ["comparison", "Expected one published ballot style, found 0"],
    ["comparison", "Winners: ['Alice'] != ['Alice', 'Bob']"],
]

test("every real failure message gets the catalog entry written for it", () => {
    for (const [id, message] of REAL) {
        assert.equal(interpret(message)?.id, id, message.slice(0, 120))
    }
})

test("every catalog entry is used by a real message, and reads plainly", () => {
    const used = new Set(REAL.map(([id]) => id))
    for (const entry of CATALOG) {
        assert.ok(used.has(entry.id), entry.id + " has no real example")
        for (const key of ["title", "meaning", "next"]) {
            assert.ok(entry[key].length > 10 && entry[key].length < 260, entry.id + "." + key)
        }
    }
    assert.equal(new Set(CATALOG.map(entry => entry.id)).size, CATALOG.length)
})

test("a ballot refusal names what its harvest code means", () => {
    const found = interpret("Expected a refusal with InsertFailedExceedsAllowedRevotes; Voter 3's ballot was refused with CheckStatusFailed: CLOSED")
    assert.equal(found.details.length, 2)
    assert.match(found.details.join(" "), /num_allowed_revotes/)
    assert.match(found.details.join(" "), /NOT_STARTED or CLOSED/)
})

test("setup and teardown wrappers add context; unknown messages are not guessed", () => {
    const found = interpret("Setup failed:\nNo keyword with name 'Open The Event' found.")
    assert.equal(found.id, "keyword-arguments")
    // The keyword libraries are step-robot's Rust: no hint sends the reader to Python.
    assert.doesNotMatch(`${found.meaning} ${found.next}`, /Python/)
    assert.match(found.context[0], /setup failed/)
    assert.equal(interpret("Parent suite setup failed:\nsomething odd").id, "context")
    assert.equal(interpret("The moon is made of cheese"), null)
    assert.equal(interpret(""), null)
    assert.equal(interpret(undefined), null)
})

test("expected and actual come out of the battery's and Robot's comparisons", () => {
    assert.deepEqual(comparison("Stored contest presentation.candidates_order: expected 'random', got 'alphabetical'"),
        {kind: "pair", subject: "Stored contest presentation.candidates_order", expected: "random", actual: "alphabetical"})
    // Robot's BuiltIn says "<observed> != <expected>".
    assert.deepEqual(comparison("Winners: ['Alice'] != ['Alice', 'Bob']"),
        {kind: "pair", subject: "Winners", expected: "['Alice', 'Bob']", actual: "['Alice']"})
    assert.deepEqual(comparison("3 != 4"), {kind: "pair", subject: undefined, expected: "4", actual: "3"})
    assert.deepEqual(comparison("The candidate form shows '' for external_id, not 'ext-42'"),
        {kind: "pair", subject: "The candidate form · external_id", expected: "ext-42", actual: ""})
    assert.deepEqual(comparison("The tally's winner should be Alice but was Bob"),
        {kind: "pair", subject: "The tally's winner", expected: "Alice", actual: "Bob"})
    assert.deepEqual(comparison("Expected one published ballot style, found 0"),
        {kind: "pair", subject: undefined, expected: "one published ballot style", actual: "0"})
    const diff = comparison("Multiline strings are different:\n--- first\n+++ second\n@@ -1,2 +1,2 @@\n Alice 3\n-Bob 2\n+Bob 1")
    assert.equal(diff.kind, "diff")
    assert.equal(diff.subject, "Multiline strings are different:")
    assert.deepEqual(diff.lines.map(line => line.sign), ["file", "file", "hunk", " ", "-", "+"])
    // A refusal's "Expected a refusal with X; ..." is not a value comparison.
    assert.equal(comparison("Expected a refusal with InsertFailedExceedsAllowedRevotes; Voter 3's ballot was accepted"), null)
    assert.equal(comparison("Error! Import election event task failed"), null)
})

test("the failed path runs from the story's line to the keyword that failed", () => {
    const steps = [{title: "Given an election", status: "passed"},
        {title: "Then Alice has 4 votes", status: "failed", steps: [{title: "Read Results", status: "passed"},
            {title: "Should Be Equal", status: "failed", args: ["3", "4"]}]}]
    assert.deepEqual(failedPath(steps).map(step => step.title), ["Then Alice has 4 votes", "Should Be Equal"])
    assert.deepEqual(failedPath([]), [])
    assert.deepEqual(failedPath(undefined), [])
})
