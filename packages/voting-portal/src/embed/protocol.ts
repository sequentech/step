// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

/**
 * The messages between the voting portal's embed (`embed.html`) and the window that frames
 * it, the Election Test Explorer. The parent sends a publication preview document, the one
 * `PreviewPublicationEvent` fetches for an administrator's preview; the embed renders the
 * portal's own screens for one area of it and says which screen the voter is on.
 *
 * This is protocol `sequent.voter-preview`, version 2, as the OVCS voter preview speaks it.
 * This release's embed opens the start, voting and review screens, and places no telephone
 * call: it answers a `call` with `failed`.
 */
export const EMBED_PROTOCOL = "sequent.voter-preview"
export const EMBED_VERSION = 2

export enum EmbedMessageType {
    /** Embed to parent: listening for `show`. Sent once the page has loaded. */
    READY = "ready",
    /** Parent to embed: open a new voter session at a screen. */
    SHOW = "show",
    /** Embed to parent: the voter is on this screen, after `show` or their own navigation. */
    SHOWN = "shown",
    /** Embed to parent: a request was refused, or the portal could not show the document. */
    FAILED = "failed",
    /** Parent to embed: place a telephone call; not offered by this release's embed. */
    CALL = "call",
}

/** The screens of an election this release's embed opens, by their route. */
export enum PreviewScreen {
    START = "start",
    VOTE = "vote",
    REVIEW = "review",
}

export const PREVIEW_SCREENS: readonly string[] = Object.values(PreviewScreen)

/** The class each screen's route gives its page once it is drawn. */
export const SCREEN_CLASS: Record<PreviewScreen, string> = {
    [PreviewScreen.START]: "start-screen",
    [PreviewScreen.VOTE]: "voting-screen",
    [PreviewScreen.REVIEW]: "review-screen",
}

/** How the voter reaches the portal: the embed shows the online portal. */
export const ONLINE_CHANNEL = "online"

/** The tenant of a document whose rows name none; nothing is fetched with it. */
export const EMBED_TENANT = "preview"

type Row = Record<string, unknown>

/** What `PreviewPublicationEvent` reads: the publication's ballot styles and its rows. */
export interface PreviewDocument {
    ballot_styles: Row[]
    elections: Row[]
    election_event: Row
    support_materials: Row[]
    documents: Row[]
}

export interface ShowRequest {
    document: PreviewDocument
    areaId: string
    /** The election whose screens open; by default the area's first. */
    electionId: string
    screen: PreviewScreen
    /** A voting portal language code; by default the event's own. */
    language?: string
}

export type EmbedReply =
    | {type: EmbedMessageType.READY}
    | {type: EmbedMessageType.SHOWN; screen?: PreviewScreen; path: string}
    | {type: EmbedMessageType.FAILED; issues: string[]}

export const embedMessage = (message: EmbedReply) => ({
    protocol: EMBED_PROTOCOL,
    version: EMBED_VERSION,
    ...message,
})

/** A message of this protocol that cannot be followed; `issues` name each field. */
export class EmbedMessageError extends Error {
    readonly issues: string[]

    constructor(issues: string[]) {
        super(`Invalid voter preview message:\n- ${issues.join("\n- ")}`)
        this.name = "EmbedMessageError"
        this.issues = issues
    }
}

/**
 * Where a reply to a message from `origin` is posted: that origin, or any when it has none
 * to name. A page opened from `file://`, such as an Election Test Explorer report, has an
 * opaque origin, which `MessageEvent.origin` gives as `"null"` and `postMessage` refuses as
 * a target; the reply still goes only to the framing window.
 */
export const replyTarget = (origin: string) => (origin && origin !== "null" ? origin : "*")

const isObject = (value: unknown): value is Row =>
    typeof value === "object" && value !== null && !Array.isArray(value)

const isNonEmptyString = (value: unknown): value is string =>
    typeof value === "string" && value.length > 0

const describe = (value: unknown) =>
    value === undefined ? "nothing" : JSON.stringify(value)?.slice(0, 80)

function rows(issues: string[], path: string, value: unknown, optional = false): Row[] {
    if (value === undefined && optional) return []
    if (!Array.isArray(value) || !value.every(isObject)) {
        issues.push(`${path}: expected a list of objects, found ${describe(value)}`)
        return []
    }
    return value
}

/** Every problem of a preview document for one area; none when it can be shown. */
export function documentIssues(document: unknown, areaId: string, electionId?: string): string[] {
    const issues: string[] = []
    if (!isObject(document)) return [`document: expected an object, found ${describe(document)}`]
    const styles = rows(issues, "document.ballot_styles", document.ballot_styles)
    rows(issues, "document.elections", document.elections)
    rows(issues, "document.support_materials", document.support_materials, true)
    rows(issues, "document.documents", document.documents, true)
    if (!isObject(document.election_event) || !isNonEmptyString(document.election_event.id))
        issues.push("document.election_event: expected a row with an id")
    styles.forEach((style, index) => {
        for (const key of ["election_id", "election_event_id", "area_id"])
            if (!isNonEmptyString(style[key]))
                issues.push(`document.ballot_styles[${index}].${key}: expected a non-empty string`)
        if (!Array.isArray(style.contests))
            issues.push(`document.ballot_styles[${index}].contests: expected a list`)
    })
    const areaStyles = styles.filter((style) => style.area_id === areaId)
    if (isNonEmptyString(areaId) && styles.length && !areaStyles.length)
        issues.push(`areaId: no ballot style of the document is for area ${describe(areaId)}`)
    if (
        electionId !== undefined &&
        areaStyles.length &&
        !areaStyles.some((style) => style.election_id === electionId)
    )
        issues.push(`electionId: area ${areaId} has no ballot for election ${describe(electionId)}`)
    return issues
}

/** This protocol's message of that type, of this version; a message of another version throws. */
function ofType(data: unknown, type: EmbedMessageType): Row | undefined {
    if (!isObject(data) || data.protocol !== EMBED_PROTOCOL || data.type !== type) return undefined
    if (data.version !== EMBED_VERSION)
        throw new EmbedMessageError([
            `version: expected ${EMBED_VERSION}, found ${describe(data.version)}`,
        ])
    return data
}

/**
 * The request in a `show` message, or nothing for any other message. Other scripts post
 * messages to a window too, so only this protocol's `show` is read; a malformed one throws.
 */
export function readShowMessage(message: unknown): ShowRequest | undefined {
    const data = ofType(message, EmbedMessageType.SHOW)
    if (!data) return undefined

    const issues: string[] = []
    if (!isNonEmptyString(data.areaId))
        issues.push(`areaId: expected a non-empty string, found ${describe(data.areaId)}`)
    if (!PREVIEW_SCREENS.includes(data.screen as string))
        issues.push(
            `screen: this release's preview opens ${PREVIEW_SCREENS.join(", ")}, not ${describe(data.screen)}`
        )
    for (const key of ["electionId", "language"])
        if (data[key] !== undefined && !isNonEmptyString(data[key]))
            issues.push(`${key}: expected a non-empty string, found ${describe(data[key])}`)
    if (data.channel !== undefined && data.channel !== ONLINE_CHANNEL)
        issues.push(
            `channel: this release's preview shows the ${ONLINE_CHANNEL} portal, not ${describe(data.channel)}`
        )
    issues.push(
        ...documentIssues(
            data.document,
            data.areaId as string,
            data.electionId as string | undefined
        )
    )
    if (issues.length) throw new EmbedMessageError(issues)

    const source = data.document as Row
    const document: PreviewDocument = {
        ballot_styles: source.ballot_styles as Row[],
        elections: source.elections as Row[],
        election_event: source.election_event as Row,
        support_materials: (source.support_materials as Row[] | undefined) ?? [],
        documents: (source.documents as Row[] | undefined) ?? [],
    }
    const areaId = data.areaId as string
    const electionId =
        (data.electionId as string | undefined) ??
        String(document.ballot_styles.find((style) => style.area_id === areaId)?.election_id)
    return {
        document,
        areaId,
        electionId,
        screen: data.screen as PreviewScreen,
        language: data.language as string | undefined,
    }
}

/** Whether a message is this protocol's `call`, which this release's embed refuses. */
export const isCallMessage = (message: unknown) =>
    ofType(message, EmbedMessageType.CALL) !== undefined

/** The screen a route of the embed shows, from its last path segment. */
export function screenOf(path: string): PreviewScreen | undefined {
    const last = path.split("?")[0].split("/").filter(Boolean).pop()
    return PREVIEW_SCREENS.includes(last ?? "") ? (last as PreviewScreen) : undefined
}

/** The tenant a document's rows name. */
export function tenantOf(document: PreviewDocument): string {
    const named = document.election_event.tenant_id ?? document.ballot_styles[0]?.tenant_id
    return isNonEmptyString(named) ? named : EMBED_TENANT
}
