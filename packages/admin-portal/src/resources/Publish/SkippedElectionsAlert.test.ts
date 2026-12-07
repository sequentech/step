// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {
    ESkippedElectionsVariant,
    skippedElectionsTitle,
    skippedElectionText,
} from "./SkippedElectionsAlert"

const t = (key: string, options?: Record<string, unknown>) => `${key} ${JSON.stringify(options)}`

it("explains a Post left closed by the seal policy", () => {
    expect(
        skippedElectionText(t, {
            election_id: "e1",
            election_name: "Madrid Post",
            reason: "ballot-box-seal-policy",
        })
    ).toBe('publish.skippedElections.ballotBoxSealPolicy {"name":"Madrid Post"}')
})

it("names the election by id without a name, and shows an unknown reason as is", () => {
    expect(skippedElectionText(t, {election_id: "e1", reason: "future-reason"})).toBe(
        'publish.skippedElections.other {"name":"e1","reason":"future-reason"}'
    )
})

it("explains a Post left out of the event publication for want of a keys ceremony", () => {
    expect(
        skippedElectionText(t, {
            election_id: "e1",
            election_name: "Madrid Post",
            reason: "keys-ceremony-missing",
        })
    ).toBe('publish.skippedElections.keysCeremonyMissing {"name":"Madrid Post"}')
})

it("explains a Post left out of the event publication while its keys ceremony runs", () => {
    expect(
        skippedElectionText(t, {
            election_id: "e1",
            election_name: "Lisbon Post",
            reason: "keys-ceremony-unfinished",
        })
    ).toBe('publish.skippedElections.keysCeremonyUnfinished {"name":"Lisbon Post"}')
})

it("shows an unknown keys reason through the generic text", () => {
    expect(
        skippedElectionText(t, {
            election_id: "e1",
            election_name: "Lisbon Post",
            reason: "keys-ceremony-revoked",
        })
    ).toBe('publish.skippedElections.other {"name":"Lisbon Post","reason":"keys-ceremony-revoked"}')
})

it("titles the list by what left the elections out", () => {
    expect(skippedElectionsTitle(t, ESkippedElectionsVariant.VOTING_STATUS_CHANGE, 2)).toBe(
        'publish.skippedElections.title {"count":2}'
    )
    expect(skippedElectionsTitle(t, ESkippedElectionsVariant.PUBLICATION, 3)).toBe(
        'publish.skippedElections.publicationTitle {"count":3}'
    )
})

it("explains a Post an event-wide Start left out for having no published ballots", () => {
    expect(
        skippedElectionText(t, {
            election_id: "e1",
            election_name: "Madrid Post",
            reason: "no-published-ballots",
        })
    ).toBe('publish.skippedElections.noPublishedBallots {"name":"Madrid Post"}')
})
