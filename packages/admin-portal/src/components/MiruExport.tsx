// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React, {useEffect, useMemo, useState} from "react"
import {useTranslate} from "react-admin"
import {Box, CircularProgress, MenuItem} from "@mui/material"
import {useTranslation} from "react-i18next"
import {styled} from "@mui/material/styles"
import {theme} from "@sequentech/ui-essentials"
import {tallyQueryData, TallyDataSnapshot} from "@/atoms/tally-candidates"
import {useSQLQuery} from "@/hooks/useSQLiteDatabase"
import {useAtomValue} from "jotai"
import {maxBy} from "lodash"

const MAX_DRAWN_AREAS = 1000
const AREAS_PER_PAGE = 50
const AREA_HEIGHT = 36

type Area = TallyDataSnapshot["sequent_backend_area"][number]

export const ExportButton = styled("div")`
    cursor: pointer;
    margin-left: 10px;
    margin-right: 10px;
    padding: 5px 10px;
    background-color: transparent;
    color: ${theme.palette.primary.dark};
    font-size: 14px;
    font-weight: 500;
    line-height: 1.5;
    text-align: center;
    text-transform: uppercase;
    display: flex;
    align-items: center;
    justify-content: center;
    border-radius: 4px;
    &:hover {
        background-color: ${theme.palette.primary.dark};
        color: ${theme.palette.white};
    }
`

interface MiruExportProps {
    handleClose: () => void
    electionId: string | null
    loading?: boolean
    onCreateTransmissionPackage: (v: {area_id: string; election_id: string}) => void
    /** The areas arrive after the menu opens, and then it can need another position. */
    onAreasShown?: () => void
}

interface LongAreaListProps {
    areas: Area[]
    renderArea: (area: Area) => React.ReactNode
}

/** Scrolls on its own, and only draws the page of areas in view and those next to it. */
const LongAreaList: React.FC<LongAreaListProps> = ({areas, renderArea}) => {
    const [page, setPage] = useState(0)
    const firstDrawn = Math.max(0, page - 1) * AREAS_PER_PAGE
    const longest = useMemo(() => maxBy(areas, ({name}) => name?.length), [areas])

    return (
        <Box
            sx={{
                "maxHeight": "50vh",
                "overflowY": "auto",
                "& .MuiMenuItem-root": {height: AREA_HEIGHT, minHeight: AREA_HEIGHT},
            }}
            onScroll={({currentTarget}) =>
                setPage(Math.floor(currentTarget.scrollTop / (AREAS_PER_PAGE * AREA_HEIGHT)))
            }
        >
            {/* The longest name keeps the width of the menu while the areas drawn change. */}
            <Box aria-hidden sx={{height: 0, overflow: "hidden", visibility: "hidden"}}>
                {longest ? renderArea(longest) : null}
            </Box>
            <Box
                sx={{boxSizing: "border-box"}}
                style={{
                    height: areas.length * AREA_HEIGHT,
                    paddingTop: firstDrawn * AREA_HEIGHT,
                }}
            >
                {areas.slice(firstDrawn, firstDrawn + 3 * AREAS_PER_PAGE).map(renderArea)}
            </Box>
        </Box>
    )
}

export const MiruExport: React.FC<MiruExportProps> = ({
    handleClose,
    electionId,
    loading,
    onCreateTransmissionPackage,
    onAreasShown,
}) => {
    const {t} = useTranslation()
    const translate = useTranslate()
    const tallyData = useAtomValue(tallyQueryData)

    // An index has the contest and the area of every row, but not the election.
    const {data, isReady, error} = useSQLQuery<{area_id: string}>(
        `SELECT DISTINCT area_id FROM results_area_contest
            WHERE contest_id IN (SELECT id FROM contest WHERE election_id = ?)`,
        [electionId],
        {databaseName: tallyData?.sqliteDocumentId, enabled: !!electionId}
    )

    const areas = useMemo(() => {
        const areaIds = new Set(data.map(({area_id}) => area_id))
        return tallyData?.sequent_backend_area?.filter((area) => areaIds.has(area.id)) ?? []
    }, [data, tallyData?.sequent_backend_area])

    useEffect(() => {
        if (isReady) onAreasShown?.()
    }, [isReady, onAreasShown])

    const renderArea = (area: Area) => (
        <MenuItem
            key={area.id}
            onClick={(e: React.MouseEvent<HTMLElement>) => {
                e.preventDefault()
                e.stopPropagation()
                handleClose()
                onCreateTransmissionPackage({
                    area_id: area.id,
                    election_id: electionId!,
                })
            }}
        >
            <Box
                sx={{
                    textOverflow: "ellipsis",
                    whiteSpace: "nowrap",
                    overflow: "hidden",
                }}
            >
                <span>
                    {t("tally.exportElectionArea", {
                        name: area.name,
                    })}
                </span>
            </Box>
        </MenuItem>
    )

    if (error) return <MenuItem disabled>{translate("ra.message.error")}</MenuItem>
    if (!isReady) {
        return (
            <MenuItem
                disabled
                aria-label={t("loading")}
                sx={{"justifyContent": "center", "&.Mui-disabled": {opacity: 1}}}
            >
                <CircularProgress size={24} aria-hidden />
            </MenuItem>
        )
    }

    return areas.length > MAX_DRAWN_AREAS ? (
        <LongAreaList areas={areas} renderArea={renderArea} />
    ) : (
        <Box>{areas.map(renderArea)}</Box>
    )
}
