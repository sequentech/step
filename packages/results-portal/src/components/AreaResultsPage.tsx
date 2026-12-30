// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useEffect, useMemo, useRef, useState} from "react"
import {useSearchParams} from "react-router-dom"
import {Box, Button, Paper, Stack, Typography} from "@mui/material"
import {NumberFormatProvider} from "@sequentech/ui-core"
import {Loader} from "@sequentech/ui-essentials"
import {useTranslation} from "react-i18next"
import {fetchJson, useJson} from "@/hooks/useJson"
import {useSettings} from "@/providers/SettingsContextProvider"
import {areaContent, AreaOption, AreaRow, pathLabel, readAreas} from "@/services/areas"
import {entityClassName} from "@/services/cssClassNames"
import {contestTypeLabel, translatedLabel} from "@/services/resultLabels"
import {resultsTable} from "@/services/resultsFile"
import {
    getElectionEventPresentation,
    orderResultContestIds,
    orderResultElectionIds,
} from "@/services/resultsOrdering"
import {joinUrl} from "@/services/urls"
import {ResultsAreaLookup, ResultsManifest, ResultsRow, ResultsSqliteDataset} from "@/types/results"
import {AreaPicker} from "./AreaPicker"
import {contentStyle, ResultsPageHeader} from "./ResultsPageHeader"
import {ResultsDownload} from "./ResultsDownload"
import {ContestPanel, ElectionPanel} from "./ResultsPanels"
import {StateMessage} from "./StateMessage"

const ROOT_PARAM = "root"
const AREA_PARAM = "area"
const CONTEST_TYPE_PARAM = "type"
const ALL_ELECTIONS = ""
const ALL_CONTEST_TYPES = ""

enum ResultsScope {
    AREA = "area",
    CONTEST = "contest",
}

interface ChoicesProps {
    className: string
    label: string
    options: Array<AreaOption & {isDisabled?: boolean}>
    chosenId: string
    onChoose: (id: string) => void
}

const Choices: React.FC<ChoicesProps> = ({className, label, options, chosenId, onChoose}) => {
    const row = useRef<HTMLDivElement>(null)

    // On phones, one chosen by the page's address can be further along than the screen shows.
    useEffect(() => {
        const visible = row.current?.getBoundingClientRect()
        const chosen = row.current?.querySelector('[aria-pressed="true"]')?.getBoundingClientRect()
        if (row.current && visible && chosen) {
            row.current.scrollLeft =
                chosen.left + chosen.width / 2 - (visible.left + visible.width / 2)
        }
    }, [])

    return (
        <Box
            ref={row}
            className={`seq-results-choices ${className}`}
            role="group"
            aria-label={label}
            sx={{
                display: "flex",
                flexWrap: {md: "wrap"},
                gap: 1,
                overflowX: "auto",
                // On phones they scroll up to the edges of the screen.
                mx: {xs: -2, md: -0.5},
                px: {xs: 2, md: 0.5},
                py: 0.5,
            }}
        >
            {options.map((option) => (
                <Button
                    key={option.id}
                    className={`seq-results-choice ${option.id === chosenId ? "seq-results-choice--chosen" : ""}`}
                    variant={option.id === chosenId ? "contained" : "secondary"}
                    aria-pressed={option.id === chosenId}
                    disabled={option.isDisabled}
                    onClick={() => onChoose(option.id)}
                    sx={{"flexShrink": 0, "borderRadius": 1, "&.Mui-disabled": {opacity: 0.5}}}
                >
                    {option.label}
                </Button>
            ))}
        </Box>
    )
}

interface AreaResultsPageProps {
    manifest: ResultsManifest
    lookup: ResultsAreaLookup
    dataset: ResultsSqliteDataset
    initialElectionId?: string
    onElectionChange?: (electionId?: string) => void
    /** Looks for a newer version of the results. */
    onFileMissing: () => Promise<void>
}

/** The results of the area that a visitor chooses or searches for. */
export const AreaResultsPage: React.FC<AreaResultsPageProps> = ({
    manifest,
    lookup,
    dataset,
    initialElectionId,
    onElectionChange,
    onFileMissing,
}) => {
    const {i18n, t} = useTranslation()
    const locale = i18n.resolvedLanguage ?? i18n.language ?? manifest.default_locale ?? "en"
    const {globalSettings} = useSettings()
    const [params, setParams] = useSearchParams()
    const [electionId, setElectionId] = useState(initialElectionId ?? ALL_ELECTIONS)
    const [scope, setScope] = useState<string>(ResultsScope.AREA)
    const [checkedUrl, setCheckedUrl] = useState<string>()
    const areaTitle = useRef<HTMLHeadingElement>(null)
    const isAreaFound = useRef(false)

    const fileUrl = (name: string) =>
        joinUrl(globalSettings.PUBLIC_BUCKET_URL, `${lookup.public_path}/${name}.json`)
    const contestTypes = lookup.contest_types ?? []
    const contestType =
        contestTypes.find((type) => type === params.get(CONTEST_TYPE_PARAM)) ?? ALL_CONTEST_TYPES
    const isTypeRequired = lookup.contest_type_filter === "required"
    const isTypeMissing =
        isTypeRequired && contestTypes.length > 1 && contestType === ALL_CONTEST_TYPES
    const hasContestType = (option: ResultsAreaLookup["roots"][number], type: string) =>
        type === ALL_CONTEST_TYPES || !!option.contest_types?.includes(type)
    const root = lookup.roots.find(({id}) => id === params.get(ROOT_PARAM))
    const listName = root ? `-${root.id}` : ""
    const list = useJson<AreaRow[]>(
        root || lookup.roots.length === 0 ? fileUrl(`areas${listName}`) : undefined
    )
    const areas = useMemo(() => readAreas(list.data ?? []), [list.data])
    const area = areas.find(({id}) => id === params.get(AREA_PARAM))
    const resultsNumber = area && Math.floor(area.position / lookup.areas_per_results_file)
    const results = useJson<Partial<ResultsSqliteDataset>>(
        area && fileUrl(`results${listName}-${resultsNumber}`)
    )
    const failedUrl = [list, results].find(({hasFailed}) => hasFailed)?.url
    const shown = useMemo(
        () => (area ? {...dataset, ...results.data} : dataset),
        [area, dataset, results.data]
    )

    useEffect(() => {
        if (area && isAreaFound.current) {
            isAreaFound.current = false
            areaTitle.current?.focus()
        }
    }, [area])

    // An error is only shown once it is known that there is no newer version.
    useEffect(() => {
        if (failedUrl) {
            void onFileMissing()
                .catch(() => undefined)
                .finally(() => setCheckedUrl(failedUrl))
        }
    }, [failedUrl, onFileMissing])

    const chooseArea = (areaId?: string) => {
        const nextRoot = lookup.roots.find(({id}) => id === areaId) ?? root
        setParams(
            (current) => {
                const next = new URLSearchParams(current)
                next.delete(ROOT_PARAM)
                next.delete(AREA_PARAM)
                if (areaId) {
                    if (nextRoot) next.set(ROOT_PARAM, nextRoot.id)
                    next.set(AREA_PARAM, areaId)
                }
                return next
            },
            {replace: true, preventScrollReset: true}
        )
    }
    const chooseContestType = (nextType: string) =>
        setParams(
            (current) => {
                const next = new URLSearchParams(current)
                next.delete(CONTEST_TYPE_PARAM)
                if (nextType) next.set(CONTEST_TYPE_PARAM, nextType)
                return next
            },
            {replace: true, preventScrollReset: true}
        )
    const findArea = (areaId: string) => {
        isAreaFound.current = true
        chooseArea(areaId)
    }
    const chooseElection = (nextElectionId: string) => {
        setElectionId(nextElectionId)
        onElectionChange?.(nextElectionId || undefined)
    }

    const electionIds = useMemo(
        () => orderResultElectionIds(manifest, dataset, locale),
        [dataset, locale, manifest]
    )
    const chosenElectionIds = electionIds.filter(
        (id) => electionId === ALL_ELECTIONS || id === electionId
    )
    const isOfChosenType = (contest?: ResultsRow) =>
        contestType === ALL_CONTEST_TYPES || contest?.type === contestType
    const shownResults = (
        area
            ? shown.results_area_contest.filter((row) => row.area_id === area.id)
            : dataset.results_contest
    ).filter(
        (row) =>
            !isTypeMissing && isOfChosenType(shown.contest.find(({id}) => id === row.contest_id))
    )
    const shownManifest: ResultsManifest = {
        ...manifest,
        contests: shownResults.map((row) => ({
            election_id: String(row.election_id),
            contest_id: String(row.contest_id),
            publication_state: "published",
        })),
    }
    const panels = chosenElectionIds.flatMap((id) => {
        const contestIds = orderResultContestIds(shownManifest, shown, id, locale)
        return !area && contestIds.length === 0
            ? [<ElectionPanel key={id} dataset={dataset} electionId={id} locale={locale} />]
            : contestIds.map((contestId) => (
                  <ContestPanel
                      key={contestId}
                      dataset={shown}
                      contestId={contestId}
                      areaId={scope === ResultsScope.AREA ? area?.id : undefined}
                      locale={locale}
                  />
              ))
    })

    const electionLabel = (id: string) =>
        translatedLabel(
            dataset.election.find((row) => row.id === id),
            locale,
            t("resultsPortal.fallbackElectionName")
        )
    const isWholeContest = !area || (scope === ResultsScope.CONTEST && panels.length > 0)

    /** What the page shows, for each of the areas inside the chosen one. */
    const readTable = async () => {
        const isLoaded = area && (isWholeContest || area.inside.length === 0)
        const file = isLoaded
            ? results.data
            : await fetchJson<Partial<ResultsSqliteDataset>>(
                  fileUrl(area ? `download${listName}` : "contests")
              )
        const table = {...dataset, ...file}
        const isShown = ({id}: ResultsRow) => shownResults.some((row) => row.contest_id === id)

        return resultsTable({
            manifest,
            dataset: {
                ...table,
                contest: table.contest.filter(
                    (contest) =>
                        isOfChosenType(contest) && (!area || !isWholeContest || isShown(contest))
                ),
            },
            electionIds: chosenElectionIds,
            areas: isWholeContest ? undefined : areaContent(area),
            firstLevel: lookup.first_level,
            locale,
            t,
        })
    }
    const fileName = [
        t("resultsPortal.download.fileName"),
        electionIds.length > 1 && electionId && electionLabel(electionId),
        contestType && contestTypeLabel(contestType, t),
        root?.label,
        area?.id !== root?.id && area?.label,
        area && isWholeContest && t("resultsPortal.areaLookup.wholeContest"),
    ]
        .filter(Boolean)
        .join(" - ")

    const presentation = getElectionEventPresentation(manifest, dataset)
    const hasFailed = failedUrl !== undefined && failedUrl === checkedUrl
    const isLoading = (list.url && !list.data) || (area && !results.data)

    return (
        <NumberFormatProvider policy={presentation?.number_format_policy}>
            <Box
                className={`seq-results-page seq-results-page--by-area ${entityClassName("event", manifest.election_event_id)}`}
            >
                <ResultsPageHeader
                    title={t("resultsPortal.pageTitle")}
                    manifest={manifest}
                    dataset={dataset}
                    locale={locale}
                />
                <Box className="seq-results-page__content" sx={{...contentStyle, py: 3}}>
                    {electionIds.length > 1 && (
                        <Choices
                            className="seq-results-choices--elections"
                            label={t("resultsPortal.electionsTitle")}
                            options={[
                                {id: ALL_ELECTIONS, label: t("resultsPortal.allElections")},
                                ...electionIds.map((id) => ({id, label: electionLabel(id)})),
                            ]}
                            chosenId={electionId}
                            onChoose={chooseElection}
                        />
                    )}
                    {contestTypes.length > 1 && (
                        <Choices
                            className="seq-results-choices--contest-types"
                            label={t("resultsPortal.areaLookup.contestTypes")}
                            options={[
                                ...(isTypeRequired
                                    ? []
                                    : [
                                          {
                                              id: ALL_CONTEST_TYPES,
                                              label: t("resultsPortal.areaLookup.allContestTypes"),
                                          },
                                      ]),
                                ...contestTypes.map((type) => ({
                                    id: type,
                                    label: contestTypeLabel(type, t),
                                    isDisabled: root && !hasContestType(root, type),
                                })),
                            ]}
                            chosenId={contestType}
                            onChoose={chooseContestType}
                        />
                    )}
                    <Box
                        className="seq-results-page__columns"
                        sx={{
                            display: "grid",
                            gridTemplateColumns: {xs: "minmax(0, 1fr)", md: "340px minmax(0, 1fr)"},
                            alignItems: "start",
                            gap: 3,
                            mt: 2,
                        }}
                    >
                        <AreaPicker
                            firstLevel={lookup.first_level}
                            roots={lookup.roots.filter(
                                (option) => option === root || hasContestType(option, contestType)
                            )}
                            chosenRootId={root?.id}
                            areas={areas}
                            chosenArea={area}
                            locale={locale}
                            onChoose={chooseArea}
                            onFind={findArea}
                        />
                        <Stack
                            className="seq-results-page__results"
                            gap={2}
                            // The window, without the footer: a shorter page would scroll up while loading.
                            sx={{minHeight: isLoading ? "calc(100vh - 100px)" : 0}}
                        >
                            <Box aria-live="polite">
                                {area ? (
                                    <Box className="seq-results-area">
                                        <Typography
                                            className="seq-results-area__path"
                                            variant="body2"
                                            color="text.secondary"
                                        >
                                            {pathLabel(area.container)}
                                        </Typography>
                                        <Typography
                                            ref={areaTitle}
                                            className="seq-results-area__title"
                                            component="h2"
                                            variant="h5"
                                            tabIndex={-1}
                                            sx={{outline: "none"}}
                                        >
                                            {area.label}
                                        </Typography>
                                    </Box>
                                ) : (
                                    <Paper
                                        className="seq-results-page__invitation"
                                        variant="info"
                                        sx={{p: 2}}
                                    >
                                        {isTypeMissing
                                            ? t("resultsPortal.areaLookup.chooseContestType")
                                            : t("resultsPortal.areaLookup.invitation")}
                                    </Paper>
                                )}
                            </Box>
                            <Box
                                className="seq-results-page__tools"
                                sx={{
                                    display: "flex",
                                    flexWrap: "wrap",
                                    alignItems: "center",
                                    justifyContent: "space-between",
                                    gap: 1,
                                }}
                            >
                                {area && panels.length > 0 && (
                                    <Choices
                                        className="seq-results-choices--scope"
                                        label={t("resultsPortal.areaLookup.resultsOf")}
                                        options={[
                                            {
                                                id: ResultsScope.AREA,
                                                label: t("resultsPortal.areaLookup.thisArea"),
                                            },
                                            {
                                                id: ResultsScope.CONTEST,
                                                label: t("resultsPortal.areaLookup.wholeContest"),
                                            },
                                        ]}
                                        chosenId={scope}
                                        onChoose={setScope}
                                    />
                                )}
                                {!isLoading && !hasFailed && (
                                    <ResultsDownload
                                        key={area?.id}
                                        fileName={fileName}
                                        readTable={readTable}
                                        onFail={() => void onFileMissing().catch(() => undefined)}
                                    />
                                )}
                            </Box>
                            {hasFailed ? (
                                <StateMessage
                                    className="seq-results-state-message--load-error"
                                    title={t("resultsPortal.state.unexpectedErrorTitle")}
                                    titleComponent="h3"
                                    message={t("resultsPortal.state.loadErrorMessage")}
                                    actionLabel={t("resultsPortal.areaLookup.tryAgain")}
                                    onAction={() => window.location.reload()}
                                />
                            ) : isLoading ? (
                                <Box sx={{position: "relative", minHeight: 200}}>
                                    <Loader />
                                </Box>
                            ) : panels.length > 0 ? (
                                panels
                            ) : (
                                <Paper
                                    className="seq-results-page__empty"
                                    variant="info"
                                    sx={{p: 2}}
                                >
                                    {isTypeMissing
                                        ? t("resultsPortal.areaLookup.chooseContestType")
                                        : area && area.inside.length > 0
                                          ? t("resultsPortal.areaLookup.smallerArea")
                                          : t("resultsPortal.noResultsForSelection")}
                                </Paper>
                            )}
                        </Stack>
                    </Box>
                </Box>
            </Box>
        </NumberFormatProvider>
    )
}
