// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useEffect, useMemo, useRef, useState} from "react"
import {useSearchParams} from "react-router-dom"
import {Box, Button, Stack, Typography} from "@mui/material"
import {NumberFormatProvider, toBCP47} from "@sequentech/ui-core"
import {Loader} from "@sequentech/ui-essentials"
import {useTranslation} from "react-i18next"
import {useJson} from "@/hooks/useJson"
import {useSettings} from "@/providers/SettingsContextProvider"
import {AreaOption, AreaRow, pathLabel, readAreas} from "@/services/areas"
import {entityClassName} from "@/services/cssClassNames"
import {translatedLabel} from "@/services/resultLabels"
import {
    getElectionEventPresentation,
    orderResultContestIds,
    orderResultElectionIds,
} from "@/services/resultsOrdering"
import {publicBucketUrl} from "@/services/urls"
import {ResultsAreaLookup, ResultsManifest, ResultsSqliteDataset} from "@/types/results"
import {AreaPicker} from "./AreaPicker"
import {ContestPanel, ElectionPanel, Text} from "./ResultsPanels"
import {StateMessage} from "./StateMessage"

const ROOT_PARAM = "root"
const AREA_PARAM = "area"
const ALL_ELECTIONS = ""

// As wide as the header.
const contentStyle = {width: "100%", maxWidth: "lg", mx: "auto", px: {xs: 2, lg: 1}}

enum ResultsScope {
    AREA = "area",
    CONTEST = "contest",
}

interface ChoicesProps {
    className: string
    label: string
    options: AreaOption[]
    chosenId: string
    onChoose: (id: string) => void
}

const Choices: React.FC<ChoicesProps> = ({className, label, options, chosenId, onChoose}) => (
    <Box
        className={`seq-results-choices ${className}`}
        role="group"
        aria-label={label}
        sx={{display: "flex", flexWrap: {md: "wrap"}, gap: 1, overflowX: "auto", p: 0.5}}
    >
        {options.map((option) => (
            <Button
                key={option.id}
                className={`seq-results-choice ${option.id === chosenId ? "seq-results-choice--chosen" : ""}`}
                variant={option.id === chosenId ? "contained" : "secondary"}
                aria-pressed={option.id === chosenId}
                onClick={() => onChoose(option.id)}
                sx={{flexShrink: 0}}
            >
                {option.label}
            </Button>
        ))}
    </Box>
)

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
        publicBucketUrl(globalSettings.PUBLIC_BUCKET_URL, `${lookup.public_path}/${name}.json`)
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
    const shownResults = area
        ? shown.results_area_contest.filter((row) => row.area_id === area.id)
        : dataset.results_contest
    const shownManifest: ResultsManifest = {
        ...manifest,
        contests: shownResults.map((row) => ({
            election_id: String(row.election_id),
            contest_id: String(row.contest_id),
            publication_state: "published",
        })),
    }
    const panels = electionIds
        .filter((id) => electionId === ALL_ELECTIONS || id === electionId)
        .flatMap((id) => {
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

    const presentation = getElectionEventPresentation(manifest, dataset)
    const hasFailed = failedUrl !== undefined && failedUrl === checkedUrl
    const isLoading = (list.url && !list.data) || (area && !results.data)

    return (
        <NumberFormatProvider policy={presentation?.number_format_policy}>
            <Box
                className={`seq-results-page seq-results-page--by-area ${entityClassName("event", manifest.election_event_id)}`}
            >
                <Box
                    className="seq-results-page__header"
                    sx={{bgcolor: "brandColor", color: "white", py: {xs: 4, md: 6}}}
                >
                    <Box className="seq-results-page__intro" sx={contentStyle}>
                        <Text className="seq-results-page__event">
                            {translatedLabel(dataset.election_event[0], locale, "")}
                        </Text>
                        <Typography
                            className="seq-results-page__title"
                            component="h1"
                            variant="h3"
                            sx={{fontSize: {xs: 32, md: 44}, my: 1}}
                        >
                            {t("resultsPortal.pageTitle")}
                        </Typography>
                        <Text className="seq-results-page__description">
                            {t("resultsPortal.publishedResultsDescription")}
                        </Text>
                        {manifest.published_at && (
                            <Text className="seq-results-page__published" variant="body2">
                                {t("resultsPortal.publishedOn", {
                                    date: new Intl.DateTimeFormat(toBCP47(locale), {
                                        dateStyle: "long",
                                        timeStyle: "short",
                                    }).format(new Date(manifest.published_at)),
                                })}
                            </Text>
                        )}
                    </Box>
                </Box>
                <Box className="seq-results-page__content" sx={{...contentStyle, py: 3}}>
                    {electionIds.length > 1 && (
                        <Choices
                            className="seq-results-choices--elections"
                            label={t("resultsPortal.electionsTitle")}
                            options={[
                                {id: ALL_ELECTIONS, label: t("resultsPortal.allElections")},
                                ...electionIds.map((id) => ({
                                    id,
                                    label: translatedLabel(
                                        dataset.election.find((row) => row.id === id),
                                        locale,
                                        t("resultsPortal.fallbackElectionName")
                                    ),
                                })),
                            ]}
                            chosenId={electionId}
                            onChoose={chooseElection}
                        />
                    )}
                    <Box
                        className="seq-results-page__columns"
                        sx={{
                            display: "grid",
                            gridTemplateColumns: {xs: "minmax(0, 1fr)", md: "320px minmax(0, 1fr)"},
                            alignItems: "start",
                            gap: 3,
                            mt: 2,
                        }}
                    >
                        <AreaPicker
                            firstLevel={lookup.first_level}
                            roots={lookup.roots}
                            chosenRootId={root?.id}
                            areas={areas}
                            chosenArea={area}
                            locale={locale}
                            onChoose={chooseArea}
                            onFind={findArea}
                        />
                        <Stack className="seq-results-page__results" spacing={2}>
                            <Box aria-live="polite">
                                {area ? (
                                    <Box className="seq-results-area">
                                        <Text
                                            className="seq-results-area__path"
                                            variant="body2"
                                            color="text.secondary"
                                        >
                                            {pathLabel(area.container)}
                                        </Text>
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
                                    <Text className="seq-results-page__invitation">
                                        {t("resultsPortal.areaLookup.invitation")}
                                    </Text>
                                )}
                            </Box>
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
                                <Text className="seq-results-page__empty">
                                    {area && area.inside.length > 0
                                        ? t("resultsPortal.areaLookup.smallerArea")
                                        : t("resultsPortal.noResultsForSelection")}
                                </Text>
                            )}
                        </Stack>
                    </Box>
                </Box>
            </Box>
        </NumberFormatProvider>
    )
}
