// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

/**
 * The messages between the admin portal's embed (`embed.html`) and the window that frames
 * it, the Election Test Explorer. The parent sends what a test left behind, an election
 * event or a tally session as rows of the portal's tables; the embed renders the portal's
 * own screens for it, read-only and with no backend. It answers `ready` once it listens,
 * then `rendered` when the screens are up or `error` when it cannot show the document.
 * Both sides refuse a version they do not know.
 */
export const ADMIN_PREVIEW_PROTOCOL = "sequent.admin-preview"
export const ADMIN_PREVIEW_VERSION = 1

export enum EAdminPreviewKind {
    /** The event's screens: its tabs, its elections, contests, candidates and areas. */
    EVENT = "event",
    /** The tally session's screen: its status, progress, logs and results. */
    TALLY = "tally",
}

export type Row = Record<string, unknown>

/** An election event and its contents, as the portal's tables hold them. */
export interface AdminEventDocument {
    version: 1
    tenantId: string
    electionEvent: Row
    elections: Row[]
    contests: Row[]
    candidates: Row[]
    areas: Row[]
    areaContests: Row[]
}

export interface TallyResultsRows {
    elections: Row[]
    contests: Row[]
    candidates: Row[]
    /** `sequent_backend_results_election_area`. */
    areas: Row[]
    areaContests: Row[]
    areaCandidates: Row[]
}

/** A tally session, its executions and the results of the newest one. */
export interface AdminTallyDocument extends Partial<Omit<AdminEventDocument, "version">> {
    version: 1
    tenantId: string
    electionEventId: string
    tallySession: Row
    executions: Row[]
    results: TallyResultsRows
    resultsEvent?: Row
    /** The event's own document, whose rows name what the results count. */
    event?: AdminEventDocument
}

export type AdminPreviewRequest =
    | {kind: EAdminPreviewKind.EVENT; data: AdminEventDocument}
    | {kind: EAdminPreviewKind.TALLY; data: AdminTallyDocument}

export type AdminPreviewReply =
    | {type: "ready"}
    | {type: "rendered"; detail: string}
    | {type: "error"; detail: string}

export const adminPreviewMessage = (reply: AdminPreviewReply) => ({
    protocol: ADMIN_PREVIEW_PROTOCOL,
    version: ADMIN_PREVIEW_VERSION,
    ...reply,
})

/** A message of this protocol that cannot be shown; `issues` name each field. */
export class AdminPreviewError extends Error {
    readonly issues: string[]

    constructor(issues: string[]) {
        super(issues.join("; "))
        this.name = "AdminPreviewError"
        this.issues = issues
    }
}

const isObject = (value: unknown): value is Row =>
    typeof value === "object" && value !== null && !Array.isArray(value)

const describe = (value: unknown) =>
    value === undefined ? "nothing" : JSON.stringify(value)?.slice(0, 80)

const isId = (value: unknown): value is string => typeof value === "string" && value.length > 0

function rows(issues: string[], path: string, value: unknown, optional = false): Row[] {
    if (value === undefined && optional) return []
    if (!Array.isArray(value)) {
        issues.push(`${path}: expected a list of rows, found ${describe(value)}`)
        return []
    }
    value.forEach((row, index) => {
        if (!isObject(row) || !isId(row.id))
            issues.push(`${path}[${index}]: expected a row with an id`)
    })
    return value as Row[]
}

function readEvent(issues: string[], path: string, value: unknown): AdminEventDocument {
    const data = isObject(value) ? value : {}
    if (!isObject(value)) issues.push(`${path}: expected an object, found ${describe(value)}`)
    if (!isObject(data.electionEvent) || !isId(data.electionEvent.id))
        issues.push(`${path}.electionEvent: expected a row with an id`)
    if (!isId(data.tenantId)) issues.push(`${path}.tenantId: expected a non-empty string`)
    return {
        version: 1,
        tenantId: data.tenantId as string,
        electionEvent: data.electionEvent as Row,
        elections: rows(issues, `${path}.elections`, data.elections),
        contests: rows(issues, `${path}.contests`, data.contests),
        candidates: rows(issues, `${path}.candidates`, data.candidates),
        areas: rows(issues, `${path}.areas`, data.areas),
        areaContests: rows(issues, `${path}.areaContests`, data.areaContests, true),
    }
}

function readTally(issues: string[], value: unknown): AdminTallyDocument {
    const data = isObject(value) ? value : {}
    if (!isObject(value)) issues.push(`data: expected an object, found ${describe(value)}`)
    if (!isId(data.tenantId)) issues.push("data.tenantId: expected a non-empty string")
    if (!isId(data.electionEventId))
        issues.push("data.electionEventId: expected a non-empty string")
    if (!isObject(data.tallySession) || !isId(data.tallySession.id))
        issues.push("data.tallySession: expected a row with an id")
    const results = isObject(data.results) ? data.results : {}
    if (!isObject(data.results)) issues.push("data.results: expected an object")
    const tally: AdminTallyDocument = {
        version: 1,
        tenantId: data.tenantId as string,
        electionEventId: data.electionEventId as string,
        tallySession: data.tallySession as Row,
        executions: rows(issues, "data.executions", data.executions),
        results: {
            elections: rows(issues, "data.results.elections", results.elections, true),
            contests: rows(issues, "data.results.contests", results.contests, true),
            candidates: rows(issues, "data.results.candidates", results.candidates, true),
            areas: rows(issues, "data.results.areas", results.areas, true),
            areaContests: rows(issues, "data.results.areaContests", results.areaContests, true),
            areaCandidates: rows(
                issues,
                "data.results.areaCandidates",
                results.areaCandidates,
                true
            ),
        },
        resultsEvent: isObject(data.resultsEvent) ? data.resultsEvent : undefined,
    }
    if (data.event !== undefined) tally.event = readEvent(issues, "data.event", data.event)
    for (const key of ["elections", "contests", "candidates", "areas", "areaContests"] as const)
        if (data[key] !== undefined) tally[key] = rows(issues, `data.${key}`, data[key])
    if (isObject(data.electionEvent)) tally.electionEvent = data.electionEvent
    return tally
}

/**
 * The request in a message, or nothing when the message is not this protocol's. Other
 * scripts post messages to a window too, so anything else is ignored; a malformed message
 * of this protocol throws with every problem named.
 */
export function readAdminPreviewMessage(message: unknown): AdminPreviewRequest | undefined {
    if (!isObject(message) || message.protocol !== ADMIN_PREVIEW_PROTOCOL) return undefined
    // Our own replies reach this window only when it is not framed.
    if ("type" in message) return undefined
    const issues: string[] = []
    if (message.version !== ADMIN_PREVIEW_VERSION)
        throw new AdminPreviewError([
            `version: expected ${ADMIN_PREVIEW_VERSION}, found ${describe(message.version)}`,
        ])
    if (message.kind === EAdminPreviewKind.EVENT) {
        const data = readEvent(issues, "data", message.data)
        if (issues.length) throw new AdminPreviewError(issues)
        return {kind: EAdminPreviewKind.EVENT, data}
    }
    if (message.kind === EAdminPreviewKind.TALLY) {
        const data = readTally(issues, message.data)
        if (issues.length) throw new AdminPreviewError(issues)
        return {kind: EAdminPreviewKind.TALLY, data}
    }
    throw new AdminPreviewError([
        `kind: expected ${Object.values(EAdminPreviewKind).join(" or ")}, found ${describe(message.kind)}`,
    ])
}

/** Where a reply goes: the sender's origin, or any when it is opaque (`file://`). */
export const replyTarget = (origin: string) => (origin && origin !== "null" ? origin : "*")
