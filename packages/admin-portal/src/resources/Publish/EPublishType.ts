// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

export enum EPublishType {
    Event = "event",
    Election = "election",
}

export enum EPublishActionsType {
    List = "list",
    Generate = "generate",
    /** Only Start, Pause and Stop: a Publish tab with no publication yet. */
    Status = "status",
}
