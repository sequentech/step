// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

/** Which voter lists of an event harvest lets the user read (/election-event/voter-list-scope). */
export enum EVoterListScope {
    /** The event's list, and that of each election they reach. */
    EVENT = "EVENT",
    /** Only the list of each election they reach. */
    ELECTION = "ELECTION",
}

export interface IVoterListScopeQuery {
    voterListScope?: {scope: EVoterListScope} | null
}

/**
 * Whether the voter list waits for harvest's scope: the event's list, for a
 * user with permission labels. Their own list of elections is already
 * filtered by those labels, so it can't tell whether they reach every one.
 */
export const needsVoterListScope = (eventLevel: boolean, permissionLabels: string[]): boolean =>
    eventLevel && permissionLabels.length > 0

/**
 * Whether the Voters tab shows its list. A user with permission labels sees
 * the event's list only when harvest's `scope` says their labels reach every
 * election of the event, as harvest refuses that list to anyone else. They
 * see the list of each election they reach.
 */
export const showVoterList = (
    eventLevel: boolean,
    permissionLabels: string[],
    scope: EVoterListScope | undefined
): boolean => !needsVoterListScope(eventLevel, permissionLabels) || scope === EVoterListScope.EVENT
