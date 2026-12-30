// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {TFunction} from "i18next"
import {ResultsManifest, ResultsRow, ResultsSqliteDataset, ResultsSqlNumber} from "@/types/results"
import {Area, areaPath, sortAreas} from "./areas"
import {contestTypeLabel, translatedLabel} from "./resultLabels"
import {orderResultCandidates, orderResultContestIds} from "./resultsOrdering"

export enum ResultsFileFormat {
    CSV = "csv",
    TXT = "txt",
}

const SEPARATORS = {
    [ResultsFileFormat.CSV]: ",",
    [ResultsFileFormat.TXT]: "\t",
}
// Spreadsheets need it to read the accents right.
const BYTE_ORDER_MARK = "\uFEFF"

export type Cell = ResultsSqlNumber | undefined

/** The text of a file that spreadsheets can open, with a line for each row. */
export const fileText = (rows: Cell[][], format: ResultsFileFormat): string => {
    const separator = SEPARATORS[format]
    const cellText = (cell: Cell) => {
        const text = String(cell ?? "")
        return /["\r\n]/.test(text) || text.includes(separator)
            ? `"${text.replace(/"/g, '""')}"`
            : text
    }
    return BYTE_ORDER_MARK + rows.map((row) => row.map(cellText).join(separator)).join("\r\n")
}

const groupBy = <T extends ResultsRow>(rows: T[], column: keyof ResultsRow): Map<string, T[]> => {
    const groups = new Map<string, T[]>()
    rows.forEach((row) => {
        const id = String(row[column])
        groups
            .set(id, groups.get(id) ?? [])
            .get(id)
            ?.push(row)
    })
    return groups
}

/** The date in the time zone of the visitor, such as "2026-11-08 06:00:00-06:00". */
const localDate = (date: string): string => {
    const time = new Date(date)
    const offset = -time.getTimezoneOffset()
    const clock = (milliseconds: number) => new Date(milliseconds).toISOString()
    const zone = clock(Math.abs(offset) * 60_000).slice(11, 16)
    const local = clock(time.getTime() + offset * 60_000).slice(0, 19)
    return `${local.replace("T", " ")}${offset < 0 ? "-" : "+"}${zone}`
}

interface ResultsTableOptions {
    manifest: ResultsManifest
    /** Its contests are the ones to include. */
    dataset: ResultsSqliteDataset
    electionIds: string[]
    /** The areas to have the results of. Without them, they are those of the whole contests. */
    areas?: Area[]
    /** The level in the tree of areas of the largest ones. */
    firstLevel: number
    locale: string
    t: TFunction
}

/**
 * A table with a row for each candidate in each contest and, with `areas`, in each area.
 * An area that contains others only has rows if some voters belong directly to it. This
 * way, each vote is in a single row. The files of different areas have the same columns,
 * so that they can be put together. A column without a title is left out.
 */
export const resultsTable = ({
    manifest,
    dataset,
    electionIds,
    areas,
    firstLevel,
    locale,
    t,
}: ResultsTableOptions): Cell[][] => {
    const sortedAreas = sortAreas(areas ?? [], locale)
    const levels = sortedAreas.reduce((most, area) => Math.max(most, areaPath(area).length), 0)
    const areaCells = new Map(
        sortedAreas.map((area, position) => {
            const path = areaPath(area)
            const cells = Array.from({length: levels}, (_, level) => path[level]?.label)
            return [area.id, {area, position, cells}]
        })
    )
    const areaOf = (row: ResultsRow) => areaCells.get(String(row.area_id))
    const totals = areas
        ? dataset.results_area_contest
              .filter((row) => {
                  const area = areaOf(row)?.area
                  const hasVoters = Number(row.elegible_census) > 0 || Number(row.total_votes) > 0
                  return area && (area.inside.length === 0 || hasVoters)
              })
              .sort((a, b) => (areaOf(a)?.position ?? 0) - (areaOf(b)?.position ?? 0))
        : dataset.results_contest
    const votes = areas ? dataset.results_area_contest_candidate : dataset.results_contest_candidate
    const votesId = (candidateId: unknown, areaId: unknown) => `${candidateId}/${areaId}`
    const castVotes = new Map(
        votes.map((row) => [votesId(row.candidate_id, row.area_id), row.cast_votes])
    )
    const contests = new Map(dataset.contest.map((contest) => [String(contest.id), contest]))
    const candidatesOf = groupBy(dataset.candidate, "contest_id")
    const totalsOf = groupBy(totals, "contest_id")
    const publishedAt = manifest.published_at && localDate(manifest.published_at)
    const shownManifest: ResultsManifest = {
        ...manifest,
        contests: dataset.contest.map(({id, election_id}) => ({
            election_id: String(election_id),
            contest_id: String(id),
            publication_state: "published",
        })),
    }

    const hasElections = manifest.election_ids.length > 1
    const hasContestTypes = !!manifest.artifacts.area_lookup?.contest_types?.length
    const titles = [
        ...(hasElections ? [t("resultsPortal.summary.election")] : []),
        ...(hasContestTypes ? [t("resultsPortal.areaLookup.contestTypes")] : []),
        t("resultsPortal.download.contest"),
        ...Array.from({length: levels}, (_, level) =>
            t(`resultsPortal.areaLookup.level${firstLevel + level}`, {
                defaultValue: `${t("resultsPortal.areaLookup.area")} ${level + 1}`,
            })
        ),
        t("resultsPortal.download.candidateId"),
        t("resultsPortal.download.candidate"),
        t("resultsPortal.download.candidateDescription"),
        t("resultsPortal.resultsAndParticipation.castVotes"),
        t("resultsPortal.summary.totalVotesCounted"),
        t("resultsPortal.summary.eligibleVoters"),
        t("resultsPortal.resultsAndParticipation.blankVotes"),
        t("resultsPortal.resultsAndParticipation.invalidVotes"),
        t("resultsPortal.download.publishedAt"),
    ]
    const rows = electionIds.flatMap((electionId) => {
        const election = dataset.election.find(({id}) => String(id) === electionId)
        const electionName = translatedLabel(
            election,
            locale,
            t("resultsPortal.fallbackElectionName")
        )

        return orderResultContestIds(shownManifest, dataset, electionId, locale).flatMap(
            (contestId): Cell[][] => {
                const contest = contests.get(contestId)
                const type = contest?.type
                const contestCells = [
                    ...(hasElections ? [electionName] : []),
                    ...(hasContestTypes ? [type && contestTypeLabel(type, t)] : []),
                    translatedLabel(
                        contest,
                        locale,
                        t("resultsPortal.fallbackContestName", {contestId})
                    ),
                ]
                const candidates = orderResultCandidates(
                    {
                        ...dataset,
                        contest: contest ? [contest] : [],
                        candidate: candidatesOf.get(contestId) ?? [],
                    },
                    contestId,
                    locale
                ).map((candidate) => ({
                    id: candidate.id,
                    cells: [
                        candidate.external_id,
                        translatedLabel(candidate, locale),
                        translatedLabel(candidate, locale, "", "description"),
                    ],
                }))

                return (totalsOf.get(contestId) ?? []).flatMap((total) =>
                    candidates.map(({id, cells}) => [
                        ...contestCells,
                        ...(areaOf(total)?.cells ?? []),
                        ...cells,
                        castVotes.get(votesId(id, total.area_id)),
                        total.total_votes,
                        total.elegible_census,
                        total.total_blank_votes,
                        total.total_invalid_votes,
                        publishedAt,
                    ])
                )
            }
        )
    })

    return [titles, ...rows].map((row) => row.filter((_, column) => titles[column]))
}
