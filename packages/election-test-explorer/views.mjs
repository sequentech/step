// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

// The portal views of a test's evidence: which embed shows each, the message it is sent,
// and a plain outline of the data for a report without that embed. Shared by the page
// (inlined as a classic script, so no imports) and the tests.

export const VOTER_PROTOCOL = "sequent.voter-preview"
export const VOTER_VERSION = 2
export const ADMIN_PROTOCOL = "sequent.admin-preview"
export const ADMIN_VERSION = 1
export const VIEW_KINDS = ["voter-ballot", "admin-event", "admin-tally"]
const LIMIT = 2000

/** The embed that renders a view kind: `{name, path, protocol, version}`. */
export function embedFor(kind) {
    if (kind === "voter-ballot") return {name: "voter", path: "embeds/voter/embed.html", protocol: VOTER_PROTOCOL, version: VOTER_VERSION}
    if (kind === "admin-event" || kind === "admin-tally") {
        return {name: "admin", path: "embeds/admin/embed.html", protocol: ADMIN_PROTOCOL, version: ADMIN_VERSION}
    }
    return null
}

const isObject = value => typeof value === "object" && value !== null && !Array.isArray(value)
const rows = value => Array.isArray(value) ? value.filter(isObject).slice(0, LIMIT) : []
const text = value => typeof value === "string" && value.trim() ? value : undefined
const shortId = id => typeof id === "string" ? (id.length > 12 ? id.slice(0, 8) + "…" : id) : "?"
const nameOf = row => text(row?.name) || text(row?.alias) || shortId(row?.id)
const count = value => Number.isFinite(value) ? value : undefined

// The voter-ballot view is the preview document itself, or `{document, areaId}`.
function voterParts(data) {
    if (!isObject(data)) return null
    const document = isObject(data.document) ? data.document : data
    if (!Array.isArray(document.ballot_styles)) return null
    const areaId = text(data.areaId) || text(rows(document.ballot_styles)[0]?.area_id)
    return {document, areaId, electionId: text(data.electionId), language: text(data.language)}
}

/** The message that asks an embed to render a view, or null when the data cannot be sent. */
export function viewMessage(kind, data) {
    if (kind === "voter-ballot") {
        const parts = voterParts(data)
        if (!parts?.areaId) return null
        const message = {protocol: VOTER_PROTOCOL, version: VOTER_VERSION, type: "show", document: parts.document,
            areaId: parts.areaId, screen: "vote"}
        if (parts.electionId) message.electionId = parts.electionId
        if (parts.language) message.language = parts.language
        return message
    }
    if (kind === "admin-event" || kind === "admin-tally") {
        if (!isObject(data)) return null
        return {protocol: ADMIN_PROTOCOL, version: ADMIN_VERSION, kind: kind === "admin-event" ? "event" : "tally", data}
    }
    return null
}

/**
 * An embed's answer: `{state: "ready" | "rendered" | "error", detail}` for this view's
 * protocol, or null for any other message.
 */
export function readReply(kind, message) {
    const embed = embedFor(kind)
    if (!embed || !isObject(message) || message.protocol !== embed.protocol) return null
    const detail = message.detail ?? message.issues ?? message.path
    const said = typeof detail === "string" ? detail : detail === undefined ? "" : JSON.stringify(detail)
    if (message.version !== embed.version) {
        return {state: "error", detail: "The portal view speaks version " + JSON.stringify(message.version) + " of " + embed.protocol +
            "; this Explorer speaks " + embed.version + "."}
    }
    if (message.type === "ready") return {state: "ready", detail: ""}
    if (message.type === "rendered" || message.type === "shown") return {state: "rendered", detail: said.slice(0, 2000)}
    if (message.type === "error" || message.type === "failed") return {state: "error", detail: said.slice(0, 4000) || "No detail given."}
    return null
}

function contestOutline(contest, candidates) {
    return {
        name: nameOf(contest), min: count(contest.min_votes), max: count(contest.max_votes),
        candidates: candidates.filter(candidate => candidate.contest_id === contest.id).map(nameOf),
    }
}

/** An admin-event view as `{name, elections: [{name, contests}], areas: [{name, contests}]}`. */
export function eventOutline(data) {
    if (!isObject(data)) return null
    const contests = rows(data.contests), candidates = rows(data.candidates)
    const elections = rows(data.elections).map(election => ({
        name: nameOf(election),
        contests: contests.filter(contest => contest.election_id === election.id).map(contest => contestOutline(contest, candidates)),
    }))
    const orphans = contests.filter(contest => !rows(data.elections).some(election => election.id === contest.election_id))
    if (orphans.length) elections.push({name: "Contests without an election", contests: orphans.map(contest => contestOutline(contest, candidates))})
    const contestName = new Map(contests.map(contest => [contest.id, nameOf(contest)]))
    const links = rows(data.areaContests)
    const areas = rows(data.areas).map(area => ({
        name: nameOf(area),
        contests: links.filter(link => link.area_id === area.id).map(link => contestName.get(link.contest_id) || shortId(link.contest_id)),
    }))
    return {name: nameOf(isObject(data.electionEvent) ? data.electionEvent : {}), elections, areas}
}

// Candidates with their votes, the winners first by position.
function standings(entries, candidateName) {
    return entries.map(row => ({
        name: candidateName(row.candidate_id), votes: count(row.cast_votes), points: count(row.points),
        position: Number.isInteger(row.winning_position) && row.winning_position > 0 ? row.winning_position : undefined,
    })).sort((a, b) => (a.position ?? Infinity) - (b.position ?? Infinity) || (b.votes ?? -1) - (a.votes ?? -1))
}

function totals(row) {
    if (!row) return {}
    return {census: count(row.elegible_census), valid: count(row.total_valid_votes), blank: count(row.blank_votes),
        invalid: (count(row.explicit_invalid_votes) ?? 0) + (count(row.implicit_invalid_votes) ?? 0)}
}

/**
 * An admin-tally view as `{status, contests: [{name, totals, candidates, winners, areas}]}`.
 * `names` is an admin-event view of the same test, if any, for the candidates' names.
 */
export function tallyOutline(data, names) {
    if (!isObject(data)) return null
    const results = isObject(data.results) ? data.results : {}
    const known = isObject(names) ? names : {}
    const lookup = list => new Map(rows(list).map(row => [row.id, nameOf(row)]))
    const candidateNames = lookup(rows(known.candidates).concat(rows(results.candidates).filter(row => text(row.name))))
    const contestNames = lookup(rows(known.contests))
    const areaNames = lookup(rows(known.areas).concat(rows(results.areas).filter(row => text(row.name))))
    const candidateName = id => candidateNames.get(id) || shortId(id)
    const contestRows = rows(results.contests)
    const ids = [...new Set(contestRows.map(row => row.contest_id).concat(rows(results.candidates).map(row => row.contest_id)))]
        .filter(id => typeof id === "string")
    const contests = ids.map(id => {
        const row = contestRows.find(item => item.contest_id === id)
        const candidates = standings(rows(results.candidates).filter(item => item.contest_id === id), candidateName)
        const areaIds = [...new Set(rows(results.areaContests).concat(rows(results.areaCandidates))
            .filter(item => item.contest_id === id).map(item => item.area_id))]
        return {
            name: text(row?.name) || contestNames.get(id) || shortId(id),
            totals: totals(row),
            candidates,
            winners: candidates.filter(item => item.position !== undefined).map(item => item.name),
            areas: areaIds.map(area => ({
                name: areaNames.get(area) || shortId(area),
                totals: totals(rows(results.areaContests).find(item => item.contest_id === id && item.area_id === area)),
                candidates: standings(rows(results.areaCandidates).filter(item => item.contest_id === id && item.area_id === area), candidateName),
            })),
        }
    })
    const session = isObject(data.tallySession) ? data.tallySession : {}
    const status = text(session.execution_status) || text(session.status) ||
        text(rows(data.executions).at(-1)?.status) || undefined
    return {status, contests}
}

/** A voter-ballot view as `{area, elections: [{name, contests}]}`. */
export function ballotOutline(data) {
    const parts = voterParts(data)
    if (!parts) return null
    const styles = rows(parts.document.ballot_styles).filter(style => !parts.areaId || style.area_id === parts.areaId)
    const electionName = new Map(rows(parts.document.elections).map(election => [election.id, nameOf(election)]))
    return {
        area: parts.areaId,
        elections: styles.map(style => ({
            name: electionName.get(style.election_id) || shortId(style.election_id),
            contests: rows(style.contests).map(contest => contestOutline(contest,
                rows(contest.candidates).map(candidate => ({...candidate, contest_id: contest.id})))),
        })),
    }
}
