// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

// What a failure message usually means. A fixed catalog of patterns taken from real
// battery failures (CI logs of both products, the release/10.1 integration runs) and
// from the messages the battery's libraries raise. Shared by the page (inlined as a
// classic script, so no imports), the CI job summary and the tests. Deterministic: the
// first entry whose pattern matches wins; nothing is guessed beyond the catalog.

// Harvest's refusal codes for a cast ballot (harvest ErrorCode, windmill CastVoteError).
const REFUSALS = {
    InsertFailedExceedsAllowedRevotes: "the voter has used every ballot the election allows (num_allowed_revotes)",
    CheckStatusFailed: "the election or event was not open for voting (NOT_STARTED or CLOSED)",
    CheckRevotesFailed: "the revote check failed: the voter already voted and revotes are limited",
    CheckPreviousVotesFailed: "the voter's earlier ballots could not be checked",
    CheckVotesInOtherAreasFailed: "the voter already voted in another area",
    BallotIdMismatch: "the ballot ID does not match the ballot's content",
    PokValidationFailed: "the ballot's proof of knowledge did not verify",
}

export const CATALOG = [
    {
        id: "no-space",
        title: "The machine ran out of disk space",
        pattern: /No space left on device|found no space left|MiB free under the run root|Stopping the lane here/i,
        meaning: "The lane stopped because the disk was (nearly) full; later tests did not run or failed for the same reason.",
        next: "Free disk space (Docker images, volumes, build caches) or raise the runner's disk. LaneGuard's minimum is STEP_E2E_SUITE_MIN_FREE_MB.",
    },
    {
        id: "fatal-stop",
        title: "The lane stopped after an earlier fatal error",
        pattern: /Test execution stopped due to a fatal error|Execution terminated by signal/i,
        meaning: "This test did not run its story: an earlier test or a guard stopped the whole lane.",
        next: "Find the first failed test of this lane; its message has the real cause (often LaneGuard's low disk space).",
    },
    {
        id: "document-missing",
        title: "A stored document was not found (404 NoSuchKey)",
        pattern: /NoSuchKey|download-document[\s\S]{0,200}\b404\b|Downloading document \S+ answered HTTP 404/i,
        meaning: "The object store has no file at the key that was asked for. Usually the document was fetched without its election event, so the key was built outside the event, or it was not uploaded yet.",
        next: "Check that the download passes the election_event_id (fetchDocument / document-download) and that the task that writes the document finished. Compare with how the admin portal downloads it.",
    },
    {
        id: "jwks",
        title: "Hasura did not accept the token's signing key yet (invalid-jwt)",
        pattern: /invalid-jwt|jwt-invalid-claims|JWKS|realm key/i,
        meaning: "A new Keycloak realm signed the token with a key that is not yet in the key set Hasura reads. It usually goes away once Hasura reloads the published keys.",
        next: "Check that the realm's keys are published, Hasura's JWKS refresh (AWS_S3_JWKS_CACHE_POLICY) and whether Hasura was restarted after the realm was created.",
    },
    {
        id: "login",
        title: "A user could not log in",
        pattern: /PasswordGrantError|LoginError|password grant for|Login page for|Login for \S+ did not return|Token exchange for|OIDC nonce mismatch|OAuth callback for|Keycloak admin \w+ /i,
        meaning: "Keycloak refused the user or the client: wrong credentials, a missing user or client, or a realm that was not imported.",
        next: "Check the realm import and the user the test created, the client secret, and Keycloak's log at that time.",
    },
    {
        id: "hasura-permission",
        title: "Hasura refused the operation for this role",
        pattern: /access-denied|permission-error|check constraint of an insert\/update permission/i,
        meaning: "The token's role may not read or write that table or column, or a row check (tenant, permission label) failed.",
        next: "Check the role and claims of the token used, and the table's permissions in hasura/metadata.",
    },
    {
        id: "hasura-field",
        title: "The GraphQL query names a field the schema does not have",
        pattern: /field ['"]?[\w.]+['"]? not found in type/i,
        meaning: "The query and the running Hasura disagree: a field of another product branch (ovcs vs release/10.1), metadata not applied, or the wrong Hasura instance.",
        next: "Check the product the lane runs for, the query in the library, and that the stack's Hasura metadata and migrations are this branch's.",
    },
    {
        id: "hasura-constraint",
        title: "The database refused the row (constraint)",
        pattern: /Uniqueness violation|constraint-violation|Foreign key violation|duplicate key value|violates (?:unique|foreign key|check|not-null) constraint|postgres-error|data-exception/i,
        meaning: "The row conflicts with data already stored (a name or ID used twice, data left by an earlier test) or points at a row that does not exist.",
        next: "Check the fixture's names and IDs, what earlier tests in the same event created, and the constraint named in the message.",
    },
    {
        id: "hasura-request",
        title: "Hasura rejected the request",
        pattern: /GraphQLError|validation-failed|parse-failed|Hasura answered HTTP/i,
        meaning: "The GraphQL request was malformed for this schema or Hasura failed while running it.",
        next: "Read the error's extensions.code and path; compare the query with hasura/metadata and the Hasura log.",
    },
    {
        id: "wrong-refusal",
        title: "Refused, but for another reason than the test expects",
        pattern: /The refusal does not report|Expected a refusal mentioning/i,
        meaning: "The operation was refused as expected, but its message does not name the expected reason. Often an earlier, unrelated step failed first (for example a b3 board upsert during an import).",
        next: "Read the task log appended after the message (the lines starting with Error:); the first error there is the real cause.",
    },
    {
        id: "ballot-refusal",
        title: "The ballot was accepted or refused differently than expected",
        pattern: /Expected (?:a refusal|ballot)\b|InsertFailed\w*|CheckStatusFailed|CheckRevotesFailed|CheckPreviousVotesFailed|CheckVotesInOtherAreasFailed|BallotIdMismatch|PokValidationFailed/,
        meaning: "Harvest decided differently about the cast ballot than the story expects.",
        detail(message) {
            const codes = Object.keys(REFUSALS).filter(code => message.includes(code))
            return codes.map(code => code + ": " + REFUSALS[code] + ".")
        },
        next: "Check the election's status and voting dates, num_allowed_revotes, the voter's area, and harvest's insert_cast_vote checks.",
    },
    {
        id: "task-failed",
        title: "A background task failed (Windmill)",
        pattern: /task failed|ended in (?:FAILED|CANCELLED)|Failed tasks:|The import was refused|key ceremony ended|The tally ended in/i,
        meaning: "step-cli or the library only says that the task failed; the reason is in the task's own execution log.",
        next: "Open the event's task logs (tasks_execution) or the Windmill worker log for that time; the first Error: line is the cause.",
    },
    {
        id: "step-cli",
        title: "A step-cli command failed",
        pattern: /StepCliError|step-cli \(.*\) failed \(exit|Error! |No ID in step-cli output|returned non-zero exit status/i,
        meaning: "The command-line client exited with an error; its output is quoted in the message.",
        next: "Read the quoted output (head and tail). Rerun the same step command against the stack if it is still up.",
    },
    {
        id: "keyword-arguments",
        title: "A keyword was called with the wrong arguments or does not exist",
        pattern: /expected (?:\d+(?: to \d+)?|at least \d+) arguments?, got \d+|No keyword with name|Unknown (?:outcome|setting owner)/i,
        meaning: "The .robot story and the keyword library disagree: a renamed keyword, a changed signature, or a Rust port that differs from the Python library.",
        next: "Compare the keyword's signature in scripts/e2e/robot/battery (Python) and packages/step-robot/src/libraries (Rust) with the call in the story.",
    },
    {
        id: "variable-missing",
        title: "A variable or environment variable is not set",
        pattern: /(?:Environment )?[Vv]ariable '[$%@&]\{[^}]*\}' not found/,
        meaning: "The story uses a variable that no setup or lane configuration defined.",
        next: "Check the suite's Variables and setup, and the lane's environment in run.sh / run-battery.sh.",
    },
    {
        id: "missing-tool",
        title: "A required tool is missing",
        pattern: /command not found|No such file or directory|is missing; set|is not installed|could not run \(exit/i,
        meaning: "A binary the test calls was not built or is not on the driver's path.",
        next: "Check the build step of the lane (build.sh, STEP_E2E_BIN_DIR) and the tool named in the message.",
    },
    {
        id: "service-down",
        title: "A service of the stack was not reachable",
        pattern: /is unhealthy|dependency failed to start|Connection refused|Max retries exceeded|ECONNREFUSED|Bad Gateway|Service Unavailable/i,
        meaning: "A container was down, restarting or not healthy when the test called it.",
        next: "Check docker compose ps and that service's log for crashes around that time.",
    },
    {
        id: "admin-form-value",
        title: "An admin form shows another value than the one written",
        pattern: /The .{1,80} form shows .{0,400} for \S+/,
        meaning: "The form lost or changed the typed value. Seen when react-admin resets the form after a late GraphQL read reloads its record.",
        next: "Rerun the test alone; check that the page settled (AdminPortal._open waits for GraphQL traffic) and the save's _set in the Hasura log.",
    },
    {
        id: "element-count",
        title: "The page did not have exactly one matching element",
        pattern: /matched \d+ [\w ]+, not one|matched \d+ elements/i,
        meaning: "The page was not in the expected state: still loading, a dialog open twice, or a changed layout.",
        next: "Look at the browser lane's screenshot or trace at that step; check whether the page had settled.",
    },
    {
        id: "browser-timeout",
        title: "A browser action timed out",
        pattern: /TimeoutError: (?:Locator|Page|Frame|ElementHandle)\.\w+: Timeout \d+ms exceeded|could not be clicked within|None of .{1,200} appeared within|did not settle after|did not appear after/i,
        meaning: "An element never became visible or actionable, or a navigation did not happen in time. Often a slow first load or a navigation race: it may pass on a rerun.",
        next: "The \"waiting for\" line names the locator. Check the page path, the portal's console and GraphQL errors, and whether it fails again on a rerun.",
    },
    {
        id: "poll-timeout",
        title: "Waited too long for a condition",
        pattern: /Timed out after [\d.]+ ?s waiting for|did not finish in \d+/i,
        meaning: "A polled state was never reached. The \"last error\" or \"Last observed\" part says where it stopped.",
        next: "Read the last observed value; check the service that should have changed it (task, tally, harvest) for errors.",
    },
    {
        id: "robot-timeout",
        title: "The test or a keyword ran out of time",
        pattern: /(?:Test|Keyword) timeout .{1,40} exceeded/i,
        meaning: "The whole test, or one keyword, took longer than its [Timeout]: a slow stack or a step that hung.",
        next: "Find the step that ran longest in the story below and the service it waits for.",
    },
    {
        id: "velvet",
        title: "The independent count (velvet) failed",
        pattern: /velvet (?:did not finish|refused the count|failed)/i,
        meaning: "velvet could not count the exported ballots, or refused them.",
        next: "Read velvet's quoted output and the exported configuration it was given.",
    },
    {
        id: "comparison",
        title: "The result differs from what the story expects",
        pattern: /: expected .+, got |\bexpected .{1,400}?, (?:got|found) |Expected one .+, found \d+| != |should (?:be|have) .{1,400}? but (?:was|is|got|has)/im,
        meaning: "The product stored or showed something else. Either a product change (regression or intended) or an outdated expectation in the story.",
        next: "Compare expected and actual below; check recent changes to that setting in the product and in the story's data.",
    },
]

// Robot wraps the real message of a setup, a teardown or several failures.
const CONTEXTS = [
    [/^Parent suite setup failed:/i, "The suite's setup failed, so this test did not run its own steps."],
    [/^Setup failed:/i, "The test's setup failed before its story started."],
    [/Teardown failed:/i, "The teardown failed: the story may have passed, but cleaning up did not."],
    [/^Several failures occurred:/i, "Several steps failed; the first one is usually the cause of the others."],
]

/**
 * The catalog entry for a failure message: `{id, title, meaning, next, details, context}`,
 * or null when no entry matches.
 */
export function interpret(message) {
    if (typeof message !== "string" || !message) return null
    const text = message.length > 20000 ? message.slice(0, 20000) : message
    const context = CONTEXTS.filter(([pattern]) => pattern.test(text)).map(([, note]) => note)
    for (const entry of CATALOG) {
        if (!entry.pattern.test(text)) continue
        return {
            id: entry.id, title: entry.title, meaning: entry.meaning, next: entry.next,
            details: entry.detail ? entry.detail(text) : [], context,
        }
    }
    return context.length ? {id: "context", title: "See the inner failure", meaning: context[0], next:
        "Read the message after the first line; it is the failure of the setup, teardown or step.", details: [], context: context.slice(1)} : null
}

// A Python repr: 'text' or "text"; show the text.
function unquote(value) {
    const text = value.trim()
    const match = /^(['"])([\s\S]*)\1$/.exec(text)
    return match ? match[2] : text
}

/**
 * The comparison inside a message, when it has a recognisable one:
 * `{kind: "pair", subject, expected, actual}` or `{kind: "diff", lines: [{sign, text}]}`.
 */
export function comparison(message) {
    if (typeof message !== "string" || !message) return null
    const text = message.length > 20000 ? message.slice(0, 20000) : message
    // A multi-line diff (Robot's "Multiline strings are different", unified diffs).
    const lines = text.split("\n")
    const minus = lines.findIndex(line => /^--- /.test(line))
    if (minus >= 0 && /^\+\+\+ /.test(lines[minus + 1] || "")) {
        const body = lines.slice(minus)
        return {kind: "diff", subject: lines.slice(0, minus).join(" ").trim() || undefined,
            lines: body.slice(0, 400).map(line => ({sign: /^(?:---|\+\+\+) /.test(line) ? "file" : line.startsWith("@@") ? "hunk" :
                line[0] === "+" ? "+" : line[0] === "-" ? "-" : " ", text: line}))}
    }
    const pair = (subject, expected, actual) => ({kind: "pair", subject: subject ? subject.trim() : undefined,
        expected: unquote(expected), actual: unquote(actual)})
    for (const line of lines) {
        let match
        // The battery's own: "<what>: expected <x>, got <y>".
        if ((match = /^(?:(.{1,300}?): )?[Ee]xpected (.+?), (?:got|found|but got) (.+)$/.exec(line))
            && !/^(?:a refusal|ballot )/i.test(match[2])) {
            return pair(match[1], match[2], match[3])
        }
        // "The candidate form shows '' for external_id, not 'X'".
        if ((match = /^(The .{1,80} form) shows (.*) for (\S+), not (.+)$/.exec(line))) {
            return pair(match[1] + " · " + match[3], match[4], match[2])
        }
        // "... should be X but was Y".
        if ((match = /^(.{0,300}?)\bshould (?:be|equal|have) (.+?),? but (?:was|is|got|has) (.+)$/i.exec(line))) {
            return pair(match[1].replace(/[\s:]+$/, ""), match[2], match[3])
        }
        // Robot's BuiltIn: "[<msg>: ]<first> != <second>" (first is what was observed).
        if ((match = /^(?:(.{1,300}?): )?(.+?) != (.+)$/.exec(line))) {
            return pair(match[1], match[3], match[2])
        }
    }
    return null
}

/** The failed steps from the story's line down to the keyword that failed. */
export function failedPath(steps, path = []) {
    const failed = (steps || []).find(step => step.status === "failed")
    if (!failed) return path
    return failedPath(failed.steps, path.concat(failed))
}
