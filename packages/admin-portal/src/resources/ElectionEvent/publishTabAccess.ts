// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {IPermissions} from "@/types/keycloak"

/** What an event's Publish tab holds for the signed-in user (meta#15804). */
export enum EEventPublishTab {
    /** No Publish tab. */
    NONE = "none",
    /** The ordinary Publish tab, with "Lock down now" on its toolbar. */
    PUBLISH = "publish",
    /**
     * Only "Lock down now": the user may schedule the event's lockdown but has
     * no Publish tab, so no publication is read or acted on.
     */
    LOCKDOWN_ONLY = "lockdown-only",
}

/**
 * Lock down now used to sit above the tabs, for anyone who may schedule the
 * event. It now lives in the Publish tab; a user who may schedule but has no
 * Publish tab keeps it there, alone. While locked down there is no tab: the
 * lockdown banner offers ending it.
 */
export const eventPublishTab = (
    isAuthorized: (permissions: IPermissions | IPermissions[]) => boolean,
    event: {locked: boolean; archived: boolean}
): EEventPublishTab => {
    if (event.locked) {
        return EEventPublishTab.NONE
    }
    if (isAuthorized(IPermissions.ELECTION_EVENT_PUBLISH_TAB)) {
        return EEventPublishTab.PUBLISH
    }
    if (!event.archived && isAuthorized(IPermissions.SCHEDULED_EVENT_WRITE)) {
        return EEventPublishTab.LOCKDOWN_ONLY
    }
    return EEventPublishTab.NONE
}
