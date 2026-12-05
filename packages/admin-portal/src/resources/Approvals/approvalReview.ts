// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// What the Approvals queue and the review of one enrollment say about an
// application: who applied, what happened to it and how it compares with a
// voter of the registry.
import {IApplicationsStatus} from "@/types/applications"
import {
    EFieldMatch,
    EIdentityMethod,
    EMatrixReason,
    FieldLabel,
    Translate,
    readConditions,
} from "./approvalMatrix"
import type {IRuleConditions} from "./approvalMatrix"
import type {ILogRow} from "@/components/logs/LogEntryDialog"

const KEY = "approvalsScreen"

/** Identity documents whose first and middle name are compared together. */
const JOINT_NAME_DOCUMENTS = ["seamanBook", "driversLicense"]
/**
 * A passport's machine-readable zone gives the given names in one field. A
 * Philippine passport leaves the middle name out of it, other issuers write
 * every given name there: unless the enrollment has a middle name of its own,
 * they are compared with the voter's first name, alone or with the middle name.
 */
const PASSPORT = "philippinePassport"
const ID_CARD_TYPE_FIELD = "sequent.read-only.id-card-type"
const FIRST_NAME = "firstName"
const MIDDLE_NAME = "middleName"
/** Whether viz-ocr found a middle name in the passport's visual zone ("true" / "false"). */
const MIDDLE_NAME_OCR_PRESENT = "middleNameOcrPresent"
/** How confident that reading is: A, B, or C when it wasn't read. */
const MIDDLE_NAME_OCR_TIER = "middleNameOcrTier"
/** Registry values that mean "no middle name" (`MATERNALNAME` may be empty or a placeholder). */
const NO_MIDDLE_NAME = ["", "n/a", "na", "-", "_"]

/** The voter attributes the registry lookup filters by name instead of as an attribute. */
const VOTER_COLUMNS: Record<string, "first_name" | "last_name" | "email" | "username"> = {
    firstName: "first_name",
    lastName: "last_name",
    email: "email",
    username: "username",
}

export interface IApplication {
    status?: string | null
    created_at?: string | null
    updated_at?: string | null
    applicant_data?: unknown
    annotations?: unknown
}

export interface IRegistryVoter {
    id?: string | null
    username?: string | null
    first_name?: string | null
    last_name?: string | null
    email?: string | null
    attributes?: Record<string, string[] | string | null | undefined> | null
    /** The voter's area, which the Voters list shows. */
    area?: {name?: string | null} | null
}

/** What the rules saw of the enrollment, as stored with the application. */
export interface IDecisionDetails {
    matrixVersion: number
    /** The rule's position starting at 1; empty for the last rule. */
    rule: number | null
    conditions: IRuleConditions
    identity: EIdentityMethod | null
    voterFound: boolean
    alreadyEnrolled: boolean
    /** How many registry voters the rules would have approved; more than one needs a person. */
    approvedVoters: number
    fields: Record<string, EFieldMatch>
}

export interface IComparedDetail {
    /** The compared field, or the fields compared together. */
    fields: string[]
    enrollment: string
    registry: string
    same: boolean
}

export interface ICandidate {
    voter: IRegistryVoter
    details: IComparedDetail[]
    matching: number
    alreadyEnrolled: boolean
}

const isRecord = (value: unknown): value is Record<string, unknown> =>
    typeof value === "object" && value !== null && !Array.isArray(value)

const text = (value: unknown): string =>
    typeof value === "string" ? value.trim() : typeof value === "number" ? String(value) : ""

/** The applicant's answers by attribute name. */
export function applicantData(application: IApplication): Record<string, string> {
    const data = application.applicant_data
    if (!isRecord(data)) {
        return {}
    }
    return Object.fromEntries(Object.entries(data).map(([key, value]) => [key, text(value)]))
}

const annotations = (application: IApplication): Record<string, unknown> =>
    isRecord(application.annotations) ? application.annotations : {}

/** "Juan Carlos Dela Cruz", from the names on the enrollment. */
export function applicantName(application: IApplication): string {
    const data = applicantData(application)
    return [data.firstName, data.middleName, data.lastName].filter((part) => part).join(" ")
}

/** "JC" for "Juan Carlos Dela Cruz": the first letters of the first and last word. */
export function initials(name: string): string {
    const words = name.split(/\s+/).filter((word) => word)
    if (words.length === 0) {
        return ""
    }
    const letters = words.length === 1 ? [words[0]] : [words[0], words[words.length - 1]]
    return letters.map((word) => word.charAt(0).toUpperCase()).join("")
}

/**
 * The Voter column's name: the enrollment's own middle name when it has one (read by viz-ocr
 * or typed), otherwise the matched registry voter's, which approval keeps.
 * `middleFromRegistry` says the middle name came from the voter list.
 */
export function applicantNameWithMiddle(
    application: IApplication,
    voter?: IRegistryVoter | null
): {name: string; middleFromRegistry: boolean} {
    const data = applicantData(application)
    const registryMiddle = voter ? voterValue(voter, MIDDLE_NAME) : ""
    if (foldMiddleName(data.middleName ?? "") || !foldMiddleName(registryMiddle)) {
        return {name: applicantName(application), middleFromRegistry: false}
    }
    return {
        name: [data.firstName, registryMiddle, data.lastName].filter((part) => part).join(" "),
        middleFromRegistry: true,
    }
}

/** The registry voter an application is stored under; empty when none. */
export const matchedVoterId = (application: {applicant_id?: string | null}): string =>
    application.applicant_id && application.applicant_id !== "null" ? application.applicant_id : ""

/** A comma separated annotation as a list. */
export function listAnnotation(application: IApplication, name: string): string[] {
    const value = annotations(application)[name]
    return typeof value === "string"
        ? value
              .split(",")
              .map((item) => item.trim())
              .filter((item) => item)
        : []
}

/** The decision record of an application; empty when it has none. */
export function decisionDetails(application: IApplication): IDecisionDetails | null {
    const record = annotations(application).decision
    if (!isRecord(record) || typeof record.matrix_version !== "number") {
        return null
    }
    const inputs = isRecord(record.inputs) ? record.inputs : {}
    const fields: Record<string, EFieldMatch> = {}
    Object.entries(isRecord(inputs.fields) ? inputs.fields : {}).forEach(([field, result]) => {
        if (result === EFieldMatch.MATCHES || result === EFieldMatch.DIFFERS) {
            fields[field] = result
        }
    })
    return {
        matrixVersion: record.matrix_version,
        rule: typeof record.rule === "number" ? record.rule : null,
        conditions: readConditions(record.conditions),
        identity:
            inputs.identity === EIdentityMethod.VERIFIED ||
            inputs.identity === EIdentityMethod.MANUAL_ENTRY
                ? inputs.identity
                : null,
        voterFound: inputs.voter_found === true,
        alreadyEnrolled: inputs.already_enrolled === true,
        approvedVoters:
            typeof record.accepted_candidates === "number" ? record.accepted_candidates : 0,
        fields,
    }
}

/** The compared fields of the decision that differ from the registry. */
export const differingFields = (decision: IDecisionDetails): string[] =>
    Object.entries(decision.fields)
        .filter(([, result]) => result === EFieldMatch.DIFFERS)
        .map(([field]) => field)

/** "first name, last name and embassy". */
export function joinList(items: string[], t: Translate): string {
    if (items.length < 2) {
        return items.join("")
    }
    return t(`${KEY}.summary.join`, {
        head: items.slice(0, -1).join(", "),
        last: items[items.length - 1],
    })
}

const capitalize = (value: string): string => value.charAt(0).toUpperCase() + value.slice(1)

/** The officer who decided the application by hand; empty when the rules did. */
export function decidedBy(application: IApplication): string {
    return text(annotations(application).verified_by)
}

/**
 * The two lines of the queue's "What happened" column: what the rules found,
 * and how the identity was established or who decided.
 */
export function enrollmentSummary(
    application: IApplication,
    t: Translate,
    fieldLabel: FieldLabel
): {headline: string; detail: string} {
    const decision = decisionDetails(application)
    const officer = decidedBy(application)
    const manual = decision?.identity === EIdentityMethod.MANUAL_ENTRY
    const differing = decision && decision.voterFound ? differingFields(decision) : []
    const found =
        differing.length > 0
            ? capitalize(
                  t(`${KEY}.summary.differs`, {
                      count: differing.length,
                      fields: joinList(
                          differing.map((field) => fieldLabel(field).toLowerCase()),
                          t
                      ),
                  })
              )
            : decision && !decision.voterFound
              ? t(`${KEY}.summary.noVoter`)
              : decision
                ? t(`${KEY}.summary.allMatch`)
                : ""
    const identity = manual
        ? t(`${KEY}.summary.needsFaceToFace`)
        : decision?.identity === EIdentityMethod.VERIFIED
          ? t(`${KEY}.summary.scanVerified`)
          : ""

    if (application.status === IApplicationsStatus.ACCEPTED) {
        return {
            headline: officer
                ? t(`${KEY}.summary.approvedBy`, {name: officer})
                : t(`${KEY}.summary.approvedAuto`),
            detail: found,
        }
    }
    if (application.status === IApplicationsStatus.REJECTED) {
        return {
            headline: officer
                ? t(`${KEY}.summary.rejectedBy`, {name: officer})
                : t(`${KEY}.summary.rejectedAuto`),
            detail: found,
        }
    }
    if (manual) {
        return {headline: t(`${KEY}.summary.typedByHand`), detail: identity}
    }
    return {headline: found || t(`${KEY}.summary.needsReview`), detail: identity}
}

const MINUTE = 60 * 1000
const HOUR = 60 * MINUTE
const DAY = 24 * HOUR

/** "3 hours", "9 days": how long ago the enrollment was sent. */
export function waitingTime(createdAt: string | null | undefined, now: Date, t: Translate): string {
    const sent = createdAt ? new Date(createdAt).getTime() : NaN
    if (Number.isNaN(sent)) {
        return ""
    }
    const elapsed = Math.max(0, now.getTime() - sent)
    if (elapsed >= DAY) {
        return t(`${KEY}.time.days`, {count: Math.floor(elapsed / DAY)})
    }
    if (elapsed >= HOUR) {
        return t(`${KEY}.time.hours`, {count: Math.floor(elapsed / HOUR)})
    }
    return t(`${KEY}.time.minutes`, {count: Math.max(1, Math.floor(elapsed / MINUTE))})
}

/** Lower case, without accents, hyphens or periods, as the rules compare names. */
export const comparable = (value: string): string =>
    value
        .toLowerCase()
        .replace(/-/g, " ")
        .replace(/\./g, "")
        .normalize("NFD")
        .replace(/[̀-ͯ]/g, "")
        .replace(/\s+/g, " ")
        .trim()

export const sameValue = (enrollment: string, registry: string): boolean =>
    comparable(enrollment) === comparable(registry)

/**
 * A middle name as the rules compare it: without accents (Ñ is N), any case, trimmed and
 * with single spaces; the registry's placeholders for "no middle name" are empty.
 */
export function foldMiddleName(value: string): string {
    const folded = value
        .normalize("NFKD")
        .replace(/[\u0300-\u036f]/g, "")
        .replace(/\s+/g, " ")
        .trim()
        .toUpperCase()
    return NO_MIDDLE_NAME.includes(folded.toLowerCase()) ? "" : folded
}

/** Whether two middle names are the same once folded; empty and "N/A" are the same. */
export const sameMiddleName = (enrollment: string, registry: string): boolean =>
    foldMiddleName(enrollment) === foldMiddleName(registry)

/** Whether viz-ocr read the passport and found no middle name there (tier A or B). */
const ocrReadNoMiddleName = (data: Record<string, string | undefined>): boolean =>
    (data[MIDDLE_NAME_OCR_PRESENT] ?? "").toLowerCase() === "false" &&
    ["A", "B"].includes((data[MIDDLE_NAME_OCR_TIER] ?? "").toUpperCase())

/** The viz-ocr tier of the enrollment's middle name (A, B or C); empty when it has none. */
export function middleNameOcrTier(application: IApplication): string {
    const tier = (applicantData(application)[MIDDLE_NAME_OCR_TIER] ?? "").toUpperCase()
    return ["A", "B", "C"].includes(tier) ? tier : ""
}

/** A registry voter's value of a compared field. */
export function voterValue(voter: IRegistryVoter, field: string): string {
    const column = VOTER_COLUMNS[field]
    if (column) {
        return text(voter[column])
    }
    const value = voter.attributes?.[field]
    return text(Array.isArray(value) ? value[0] : value)
}

/** Whether the enrollment's first and middle name are compared together, as the rules do. */
export function jointNames(data: Record<string, string | undefined>): boolean {
    const document = data[ID_CARD_TYPE_FIELD] ?? ""
    return (
        JOINT_NAME_DOCUMENTS.includes(document) ||
        (document === PASSPORT && !(data[MIDDLE_NAME] ?? "").trim() && !ocrReadNoMiddleName(data))
    )
}

/** Whether the enrollment's given names may leave the middle name out, as a passport's do. */
const mayOmitMiddleName = (data: Record<string, string | undefined>): boolean =>
    data[ID_CARD_TYPE_FIELD] === PASSPORT && jointNames(data)

/**
 * Compares the enrollment with a registry voter on the compared fields, the
 * way the rules do: first and middle name together for the identity documents
 * that give them together, and a passport's given names also with the first
 * name alone.
 */
export function compareWithVoter(
    application: IApplication,
    voter: IRegistryVoter,
    comparedFields: string[]
): IComparedDetail[] {
    const data = applicantData(application)
    const joint = jointNames(data) && comparedFields.includes(FIRST_NAME)
    const details: IComparedDetail[] = []
    comparedFields.forEach((field) => {
        if (joint && field === MIDDLE_NAME) {
            return
        }
        const fields = joint && field === FIRST_NAME ? [FIRST_NAME, MIDDLE_NAME] : [field]
        const enrollment = fields
            .map((name) => data[name] ?? "")
            .join(" ")
            .trim()
        const registry = fields
            .map((name) => voterValue(voter, name))
            .join(" ")
            .trim()
        const same =
            (field === MIDDLE_NAME
                ? sameMiddleName(enrollment, registry)
                : sameValue(enrollment, registry)) ||
            (joint &&
                field === FIRST_NAME &&
                mayOmitMiddleName(data) &&
                sameValue(enrollment, voterValue(voter, FIRST_NAME)))
        details.push({fields, enrollment, registry, same})
    })
    return details
}

/** A voter is already enrolled when an attribute that enrolling sets is set. */
export const isAlreadyEnrolled = (voter: IRegistryVoter, unsetAttributes: string[]): boolean =>
    unsetAttributes.some((attribute) => voterValue(voter, attribute) !== "")

/**
 * The registry voters compared with the enrollment, each once: the closest
 * first, and those already enrolled, who can't be chosen, last.
 */
export function rankCandidates(
    application: IApplication,
    voters: IRegistryVoter[],
    comparedFields: string[],
    unsetAttributes: string[]
): ICandidate[] {
    const seen = new Set<string>()
    const candidates: ICandidate[] = []
    voters.forEach((voter) => {
        const id = voter.id ?? ""
        if (!id || seen.has(id)) {
            return
        }
        seen.add(id)
        const details = compareWithVoter(application, voter, comparedFields)
        candidates.push({
            voter,
            details,
            matching: details.filter((detail) => detail.same).length,
            alreadyEnrolled: isAlreadyEnrolled(voter, unsetAttributes),
        })
    })
    return candidates.sort(
        (a, b) => Number(a.alreadyEnrolled) - Number(b.alreadyEnrolled) || b.matching - a.matching
    )
}

/** A value as the review shows it: a date written out, and a dash for none. */
export function displayValue(value: string, language: string): string {
    if (!value) {
        return "—"
    }
    const date = /^(\d{4})-(\d{2})-(\d{2})$/.exec(value)
    if (date) {
        const parsed = new Date(Date.UTC(Number(date[1]), Number(date[2]) - 1, Number(date[3])))
        if (parsed.toISOString().slice(0, 10) === value) {
            return parsed.toLocaleDateString(language, {
                day: "numeric",
                month: "short",
                year: "numeric",
                timeZone: "UTC",
            })
        }
    }
    return value
}

export type VoterFilter = Record<string, unknown>

const voterFilter = (data: Record<string, string>, fields: string[]): VoterFilter => {
    const filter: VoterFilter = {}
    const attributes: Record<string, string> = {}
    fields.forEach((field) => {
        const value = data[field]
        if (!value) {
            return
        }
        const column = VOTER_COLUMNS[field]
        if (column) {
            filter[column] = {IsLike: value}
        } else {
            attributes[field] = value
        }
    })
    return Object.keys(attributes).length > 0 ? {...filter, attributes} : filter
}

/**
 * The registry lookups that find the voters closest to the enrollment: one
 * with every compared field, and one leaving each field out, so a voter who
 * differs in one detail is found too.
 */
export function candidateFilters(
    application: IApplication,
    comparedFields: string[]
): VoterFilter[] {
    const data = applicantData(application)
    const fields = comparedFields.filter((field) => data[field])
    const lookups = [fields, ...fields.map((left) => fields.filter((field) => field !== left))]
    const filters: VoterFilter[] = []
    const seen = new Set<string>()
    lookups.forEach((lookup) => {
        const filter = voterFilter(data, lookup)
        const key = JSON.stringify(filter)
        if (Object.keys(filter).length > 0 && !seen.has(key)) {
            seen.add(key)
            filters.push(filter)
        }
    })
    return filters
}

/** The registry lookups of a free text search: by first name, last name and email. */
export function searchFilters(search: string): VoterFilter[] {
    const value = search.trim()
    if (!value) {
        return []
    }
    const words = value.split(/\s+/)
    const filters: VoterFilter[] = [
        {first_name: {IsLike: value}},
        {last_name: {IsLike: value}},
        {email: {IsLike: value}},
    ]
    if (words.length > 1) {
        filters.push({
            first_name: {IsLike: words.slice(0, -1).join(" ")},
            last_name: {IsLike: words[words.length - 1]},
        })
        filters.push({
            first_name: {IsLike: words[0]},
            last_name: {IsLike: words.slice(1).join(" ")},
        })
    }
    return filters
}

/** "Juan Dela Cruz", or the username of a voter without a name. */
export const voterName = (voter: IRegistryVoter): string =>
    [text(voter.first_name), voterValue(voter, MIDDLE_NAME), text(voter.last_name)]
        .filter((part) => part)
        .join(" ") || text(voter.username)

/** "Juan Dela Cruz (jdelacruz)", or the username of a voter without a name. */
export const voterNameAndUsername = (voter: IRegistryVoter): string => {
    const name = voterName(voter)
    const username = text(voter.username)
    return !username || name === username ? name : `${name} (${username})`
}

/** An application stored under no voter yet. */
const NO_APPLICANT = "null"

/** The voter an approved application enrolled; `null` until one is. */
export const enrolledVoterId = (
    application: IApplication & {applicant_id?: string | null}
): string | null => {
    const id = text(application.applicant_id)
    return String(application.status ?? "").toUpperCase() === IApplicationsStatus.ACCEPTED &&
        id &&
        id !== NO_APPLICANT
        ? id
        : null
}

/** "the first name is “Juan Carlos” on the enrollment and “Juan” in the registry". */
export function differenceText(
    detail: IComparedDetail,
    t: Translate,
    fieldLabel: FieldLabel
): string {
    return t(`${KEY}.review.why.difference`, {
        field: joinList(
            detail.fields.map((field) => fieldLabel(field).toLowerCase()),
            t
        ),
        enrollment: detail.enrollment || "—",
        registry: detail.registry || "—",
    })
}

/** What the enrollment flow does with an enrollment whose identity matches no registry voter. */
export enum ENoMatchingVoterPolicy {
    REJECT = "REJECT",
    PENDING_APPROVAL = "PENDING_APPROVAL",
}

const NO_MATCHING_VOTER_POLICY = "no-matching-voter-policy"

/** The event's no-matching-voter policy the enrollment flow sent with an application; empty when it sent none. */
export function noMatchingVoterPolicy(application: IApplication): ENoMatchingVoterPolicy | null {
    const value = annotations(application)[NO_MATCHING_VOTER_POLICY]
    return value === ENoMatchingVoterPolicy.REJECT ||
        value === ENoMatchingVoterPolicy.PENDING_APPROVAL
        ? value
        : null
}

/** What the approval rules decided when the enrollment was sent, which its status may not be. */
export interface IRecordedOutcome {
    decision: IApplicationsStatus | null
    /** The rejection reason the rules gave, such as `no-matching-voter`. */
    reason: string | null
    policy: ENoMatchingVoterPolicy | null
}

const STATUSES: string[] = Object.values(IApplicationsStatus)

/** The decision the rules recorded for an application; empty when it has none. */
export function recordedOutcome(application: IApplication): IRecordedOutcome | null {
    const record = annotations(application).decision
    if (!isRecord(record) || typeof record.matrix_version !== "number") {
        return null
    }
    return {
        decision: STATUSES.includes(String(record.decision))
            ? (record.decision as IApplicationsStatus)
            : null,
        reason: typeof record.reason === "string" ? record.reason : null,
        policy: noMatchingVoterPolicy(application),
    }
}

/**
 * Whether the enrollment waits for a person because the event's no-matching-voter policy
 * overrode the rules, as Windmill does: only a recorded rejection with the `NO_VOTER`
 * reason under a stored `PENDING_APPROVAL` policy. No other pending rejection is claimed
 * as the policy's doing.
 */
export function sentToPersonByPolicy(application: IApplication): boolean {
    const outcome = recordedOutcome(application)
    return (
        String(application.status ?? "").toUpperCase() === IApplicationsStatus.PENDING &&
        outcome?.decision === IApplicationsStatus.REJECTED &&
        outcome.reason === EMatrixReason.NO_VOTER &&
        outcome.policy === ENoMatchingVoterPolicy.PENDING_APPROVAL
    )
}

/**
 * The registry voter's middle name a passport's given names were compared without: the
 * passport gives no middle name, so the detail is the same on the first name alone. Empty
 * when the detail wasn't compared that way.
 */
export function middleNameNotChecked(
    application: IApplication,
    voter: IRegistryVoter,
    detail: IComparedDetail
): string {
    const data = applicantData(application)
    const middle = voterValue(voter, MIDDLE_NAME)
    return detail.same &&
        detail.fields.length === 2 &&
        detail.fields[0] === FIRST_NAME &&
        mayOmitMiddleName(data) &&
        middle &&
        !sameValue(detail.enrollment, detail.registry) &&
        sameValue(detail.enrollment, voterValue(voter, FIRST_NAME))
        ? middle
        : ""
}

/**
 * The registry voter's middle name, when a passport's given names were compared with the
 * first and middle names together because its middle name wasn't read: the Middle name row
 * then shows it as not compared. `null` for any other detail.
 */
export function middleNameNotRead(
    application: IApplication,
    voter: IRegistryVoter,
    detail: IComparedDetail
): string | null {
    return detail.fields.length === 2 &&
        detail.fields[0] === FIRST_NAME &&
        detail.fields[1] === MIDDLE_NAME &&
        mayOmitMiddleName(applicantData(application))
        ? foldMiddleName(voterValue(voter, MIDDLE_NAME)) && voterValue(voter, MIDDLE_NAME)
        : null
}

/** "The passport has no middle name, so it's compared on the first name alone: …". */
export function firstNameOnlyText(
    detail: IComparedDetail,
    voter: IRegistryVoter,
    middleName: string,
    t: Translate
): string {
    return t(`${KEY}.review.passportFirstName`, {
        enrollment: detail.enrollment,
        registry: voterValue(voter, FIRST_NAME),
        middle: middleName,
    })
}

/** The attributes, among those enrolling sets, that a voter already has: why they count as enrolled. */
export const enrolledAttributes = (voter: IRegistryVoter, unsetAttributes: string[]): string[] =>
    unsetAttributes.filter((attribute) => voterValue(voter, attribute) !== "")

/** How the registry now differs from what the rules saw when they decided. */
export enum ERegistryChange {
    /** A voter now has every compared detail of the enrollment. */
    NOW_MATCHES = "NOW_MATCHES",
    /**
     * The voter whose details all matched no longer does. The record doesn't say which
     * voter that was, so this change never names one.
     */
    NO_LONGER_MATCHES = "NO_LONGER_MATCHES",
    /** The matching voter's enrollment changed: enrolled since, or no longer. */
    ENROLLED_CHANGED = "ENROLLED_CHANGED",
}

export interface IRegistryChange {
    change: ERegistryChange
    /** The registry voter that changed, when it can be told. */
    voter: IRegistryVoter | null
}

/**
 * How the registry voters found now disagree with the comparison recorded when the
 * enrollment was decided; empty when they agree or there is no record.
 */
export function registryChange(
    decision: IDecisionDetails | null,
    candidates: ICandidate[]
): IRegistryChange | null {
    if (!decision) {
        return null
    }
    const full = candidates.filter(
        (candidate) =>
            candidate.details.length > 0 && candidate.matching === candidate.details.length
    )
    if (!decision.voterFound) {
        return full.length > 0 ? {change: ERegistryChange.NOW_MATCHES, voter: full[0].voter} : null
    }
    const recordedDiffering = differingFields(decision)
    if (recordedDiffering.length > 0) {
        const now = full.find((candidate) => !candidate.alreadyEnrolled) ?? full[0]
        return now ? {change: ERegistryChange.NOW_MATCHES, voter: now.voter} : null
    }
    if (Object.keys(decision.fields).length > 0 && full.length === 0) {
        // The closest voter now isn't necessarily the one that matched then.
        return {change: ERegistryChange.NO_LONGER_MATCHES, voter: null}
    }
    if (full.length === 1 && full[0].alreadyEnrolled !== decision.alreadyEnrolled) {
        return {change: ERegistryChange.ENROLLED_CHANGED, voter: full[0].voter}
    }
    return null
}

export interface IClosestCandidates {
    /** The candidates the review lists: the closest few, and the changed voter if not among them. */
    shown: ICandidate[]
    /** How every voter the lookup returned disagrees with the recorded comparison. */
    change: IRegistryChange | null
    /** Whether the voter the change names is already enrolled now. */
    changedNowEnrolled: boolean
}

/**
 * The registry voters a lookup returned, ranked and compared with the recorded decision.
 * Every returned voter is compared before the list is cut to `limit`: the ranking puts
 * voters not yet enrolled first, so near matches would otherwise hide an exact one.
 */
export function closestCandidates(
    application: IApplication,
    decision: IDecisionDetails | null,
    voters: IRegistryVoter[],
    comparedFields: string[],
    unsetAttributes: string[],
    limit: number
): IClosestCandidates {
    const ranked = rankCandidates(application, voters, comparedFields, unsetAttributes)
    const change = registryChange(decision, ranked)
    const changed = change?.voter
        ? ranked.find((candidate) => candidate.voter.id === change.voter?.id)
        : undefined
    const shown = ranked.slice(0, limit)
    if (changed && !shown.includes(changed)) {
        shown.push(changed)
    }
    return {shown, change, changedNowEnrolled: changed?.alreadyEnrolled ?? false}
}

const eventSeconds = (row: ILogRow): number | null => {
    const seconds = row.statement_timestamp ?? row.created
    return typeof seconds === "number" && Number.isFinite(seconds) ? seconds : null
}

/**
 * The audit event that proves who edited the registry voter `voterId` after the rules
 * decided at `decidedAt`: the latest identity provider event that is exactly
 * "Keycloak: UPDATE USER users/<voterId>", by a named user, timed after the decision.
 * Empty when nothing proves it, so the change is shown without naming anyone.
 */
export const voterEdit = (
    rows: ILogRow[],
    voterId: string,
    decidedAt: string | null | undefined
): ILogRow | null => {
    const decided = decidedAt ? new Date(decidedAt).getTime() / 1000 : NaN
    if (!voterId || Number.isNaN(decided)) {
        return null
    }
    const message = `Keycloak: UPDATE USER users/${voterId}`
    return (
        rows
            .filter((row) => {
                const seconds = eventSeconds(row)
                return (
                    (row.message ?? "").trim() === message &&
                    text(row.username) !== "" &&
                    seconds !== null &&
                    seconds > decided
                )
            })
            .sort((a, b) => (eventSeconds(b) ?? 0) - (eventSeconds(a) ?? 0))[0] ?? null
    )
}
