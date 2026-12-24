// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {test, expect, eventPath, IDS} from "./fixtures"

const COUNCIL_EXTERNAL_ID = "post-community-council"

// A test ballot is the election whose test_copy_of annotation names the real
// one, by its external id or by its id. Its name and its legacy name don't count.
for (const {scenario, testCopyOf, name = "TEST Practice", legacyName, open = true, gates} of [
    {
        scenario: "a test copy by external id",
        testCopyOf: COUNCIL_EXTERNAL_ID,
        gates: true,
    },
    {
        scenario: "a test copy by id, named without TEST",
        testCopyOf: IDS.election,
        name: "Rehearsal",
        legacyName: "Practice without legacy marker",
        gates: true,
    },
    {
        scenario: "a test copy that isn't open",
        testCopyOf: COUNCIL_EXTERNAL_ID,
        open: false,
        gates: false,
    },
    {
        scenario: "a test copy of another election",
        testCopyOf: "post-another-council",
        gates: false,
    },
    {
        scenario: "an election only named TEST",
        legacyName: "TEST Practice",
        gates: false,
    },
]) {
    for (const completedPractice of [false, true]) {
        const held = gates && !completedPractice
        test(`${scenario} ${held ? "holds" : "doesn't hold"} the actual ballot, practice vote cast: ${completedPractice}`, async ({
            page,
            portal,
        }) => {
            Object.assign(portal.data.election, {external_id: COUNCIL_EXTERNAL_ID})
            portal.publish()
            const practiceElectionId = "30000000-0000-4000-8000-000000000002"
            const practiceStyleId = "50000000-0000-4000-8000-000000000002"
            const practiceElection = {
                ...portal.data.election,
                id: practiceElectionId,
                election_id: practiceElectionId,
                presentation: {
                    ...portal.data.election.presentation,
                    i18n: {en: {name, description: "Practice before voting"}},
                },
                external_id: "post-practice",
                annotations: testCopyOf ? {test_copy_of: testCopyOf} : {},
                status: {
                    ...portal.data.election.status,
                    ...(open ? {} : {voting_status: "CLOSED", kiosk_voting_status: "CLOSED"}),
                },
            }
            if (legacyName) Object.assign(practiceElection, {name: legacyName})
            portal.s3.putJson("private", "practice-election.json", practiceElection)
            portal.s3.putJson("private", "practice-summary.json", {
                ...portal.data.summary,
                id: practiceStyleId,
            })
            portal.graphql.on("GetVoterStatus", () => ({
                data: {
                    get_ballot_files_urls: {
                        event_id: IDS.event,
                        status: portal.data.event.status,
                        files: [
                            {
                                id: IDS.style,
                                election_id: IDS.election,
                                version: "1",
                                status: portal.data.election.status,
                                num_allowed_revotes: 0,
                                voting_channels: portal.data.election.voting_channels,
                                urls: {
                                    event_url: portal.s3.presign("event.json", "test"),
                                    election_url: portal.s3.presign("election.json", "test"),
                                    summary_url: portal.s3.presign("summary.json", "test"),
                                    style_url: portal.s3.presign("style.json", "test"),
                                },
                            },
                            {
                                id: practiceStyleId,
                                election_id: practiceElectionId,
                                version: "1",
                                status: practiceElection.status,
                                num_allowed_revotes: 0,
                                voting_channels: practiceElection.voting_channels,
                                urls: {
                                    event_url: portal.s3.presign("event.json", "test"),
                                    election_url: portal.s3.presign(
                                        "practice-election.json",
                                        "test"
                                    ),
                                    summary_url: portal.s3.presign("practice-summary.json", "test"),
                                    style_url: portal.s3.presign(
                                        "unused-practice-style.json",
                                        "test"
                                    ),
                                },
                            },
                        ],
                    },
                    cast_votes: completedPractice
                        ? [
                              {
                                  id: "90000000-0000-4000-8000-000000000002",
                                  tenant_id: IDS.tenant,
                                  election_id: practiceElectionId,
                                  election_event_id: IDS.event,
                                  status: "valid",
                              },
                          ]
                        : [],
                },
            }))
            await page.goto(`${portal.origin}${eventPath}?lang=en`)
            const community = page
                .getByRole("heading", {name: "Community Council"})
                .locator("..")
                .locator("..")
            const practice = page.getByRole("heading", {name}).locator("..").locator("..")
            const practiceVote = practice.getByRole("button", {name: /click to vote/i})
            if (open) await expect(practiceVote).toBeEnabled()
            else await expect(practiceVote).toHaveCount(0)
            const actualVote = community.getByRole("button", {name: /click to vote/i})
            if (held) await expect(actualVote).toBeDisabled()
            else await expect(actualVote).toBeEnabled()
            expect(portal.graphql.callsTo("InsertCastVote")).toEqual([])
        })
    }
}
