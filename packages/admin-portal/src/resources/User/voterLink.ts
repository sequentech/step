// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

/** The event's Voters tab, selected by a link's `tabId`. */
export const VOTERS_TAB_ID = "voters"

/** The search parameter of a link to the Voters tab that names the voter to show. */
export const VOTER_LINK_PARAM = "voter"

/** The search of the event page that opens the Voters tab on the voter `username`. */
export const voterLinkSearch = (username: string): string =>
    `?${new URLSearchParams({tabId: VOTERS_TAB_ID, [VOTER_LINK_PARAM]: username}).toString()}`

/** The event page's Voters tab on the voter `username`, from any page. */
export const voterLinkTarget = (electionEventId: string, username: string) => ({
    pathname: `/sequent_backend_election_event/${electionEventId}`,
    search: voterLinkSearch(username),
})

/** The voter a link to the Voters tab names, if any. */
export const voterInLink = (search: string): string | null =>
    new URLSearchParams(search).get(VOTER_LINK_PARAM)?.trim() || null

/**
 * The Voters list filters that show the voter `username`: its Username
 * filter, which shows and can be cleared like any other.
 */
export const linkedVoterFilters = (username: string) => ({
    filter: {username: {IsLike: username}},
    displayedFilters: {"username.IsLike": true},
})
