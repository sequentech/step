// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

/** Which event of the request an unreachable election belongs to. */
export type PreflightEvent = "official" | "tested"

/** An election the admin's permission labels don't reach (meta#15613). */
export interface IUnreachableElection {
    event: PreflightEvent
    event_id: string
    election_id: string
    permission_label: string
    external_id?: string | null
    presentation?: unknown
}

const isText = (value: unknown): value is string => typeof value === "string" && !!value.trim()

/**
 * The server's pre-flight answer: the elections the check would refuse,
 * `[]` when it may run, or `null` for anything else.
 */
export const preflightGaps = (value: unknown): IUnreachableElection[] | null => {
    if (!value || typeof value !== "object") return null
    const answer = value as {preflight?: unknown; unreachable?: unknown}
    if (answer.preflight !== true || !Array.isArray(answer.unreachable)) return null
    const gaps: IUnreachableElection[] = []
    for (const item of answer.unreachable) {
        if (!item || typeof item !== "object") return null
        const gap = item as Record<string, unknown>
        if (
            (gap.event !== "official" && gap.event !== "tested") ||
            !isText(gap.event_id) ||
            !isText(gap.election_id) ||
            !isText(gap.permission_label)
        ) {
            return null
        }
        gaps.push({
            event: gap.event,
            event_id: gap.event_id,
            election_id: gap.election_id,
            permission_label: gap.permission_label,
            external_id: isText(gap.external_id) ? gap.external_id : null,
            presentation: gap.presentation ?? null,
        })
    }
    return gaps
}

/** The companion roles a signed package declares (sequent-core `CompanionRole`). */
export type CompanionRole = "final-test" | "ert"

/**
 * The companion role each event was imported as, from the signed package
 * recorded for it: null for an event imported as its configuration's own.
 */
export interface IPreflightRoles {
    official: CompanionRole | null
    tested: CompanionRole | null
}

const companionRole = (value: unknown): CompanionRole | null | undefined =>
    value === null ? null : value === "final-test" || value === "ert" ? value : undefined

/**
 * The pre-flight's companion roles, or `null` when the server didn't send
 * them (an older server, or roles it couldn't read) or sent a role this
 * client doesn't know: unknown is never read as "not a companion".
 */
export const preflightRoles = (value: unknown): IPreflightRoles | null => {
    if (!value || typeof value !== "object") return null
    const answer = value as {preflight?: unknown; roles?: unknown}
    if (answer.preflight !== true || !answer.roles || typeof answer.roles !== "object") return null
    const roles = answer.roles as Record<string, unknown>
    if (!("official" in roles) || !("tested" in roles)) return null
    const official = companionRole(roles.official)
    const tested = companionRole(roles.tested)
    if (official === undefined || tested === undefined) return null
    return {official, tested}
}

/** The distinct labels the admin would need, in a stable order. */
export const missingLabels = (gaps: IUnreachableElection[]): string[] =>
    Array.from(new Set(gaps.map((gap) => gap.permission_label))).sort()

/** harvest's code for a check refused for permission labels (a 403 before any write). */
export const OUTSIDE_PERMISSION_LABELS_CODE = "readiness-outside-permission-labels"
const OUTSIDE_PERMISSION_LABELS_MESSAGE = "Election outside the user's permission labels"

/** harvest's codes of checks refused before any lock or write. */
const REFUSED_BEFORE_WRITE_CODES = new Set([
    "Unauthorized",
    "InvalidReadinessCheck",
    "ElectionEventNotFound",
])

/**
 * Why a readiness request failed:
 * - `labels`: refused for permission labels before anything was written;
 * - `refused`: refused (permission or input) before anything was written;
 * - `ambiguous`: anything else (network, 5xx, an unreadable answer), after
 *   which evidence may have been recorded.
 */
export type ReadinessFailure =
    | {kind: "labels"; labels: string[]}
    | {kind: "refused"}
    | {kind: "ambiguous"}

export const readinessFailure = (errors: unknown): ReadinessFailure => {
    if (!Array.isArray(errors) || !errors.length) return {kind: "ambiguous"}
    const first = errors.find((error) => error && typeof error === "object") as
        | {message?: unknown; extensions?: {code?: unknown}}
        | undefined
    const code = String(first?.extensions?.code ?? "")
    const message = typeof first?.message === "string" ? first.message : ""
    if (
        code === OUTSIDE_PERMISSION_LABELS_CODE ||
        message.startsWith(OUTSIDE_PERMISSION_LABELS_MESSAGE)
    ) {
        const listed = message.slice(OUTSIDE_PERMISSION_LABELS_MESSAGE.length).replace(/^:\s*/, "")
        const labels = listed
            .split(",")
            .map((label) => label.trim())
            .filter(Boolean)
        return {kind: "labels", labels}
    }
    if (REFUSED_BEFORE_WRITE_CODES.has(code)) return {kind: "refused"}
    return {kind: "ambiguous"}
}
