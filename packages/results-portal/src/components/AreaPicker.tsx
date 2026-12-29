// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useMemo} from "react"
import {Autocomplete, Box, Button, Stack, TextField, Typography} from "@mui/material"
import {toBCP47} from "@sequentech/ui-core"
import {useTranslation} from "react-i18next"
import {Area, AreaOption, areaPath, pathLabel, searchAreas} from "@/services/areas"
import {ResultsPanel} from "./ResultsPanels"

// The panel already spaces the fields out. They take the page's font, so that an event's own font reaches them.
const fieldStyle = {
    "& .MuiInputBase-root, & .MuiInputLabel-root": {my: 0},
    "& .MuiInputBase-root, & .MuiFormLabel-root, & .MuiFormHelperText-root": {
        fontFamily: "inherit",
    },
}

interface AreaPickerProps {
    /** The level in the tree of areas of those to choose from first. */
    firstLevel: number
    /** The areas to choose from first, when each one has its own list. */
    roots: AreaOption[]
    chosenRootId?: string
    areas: Area[]
    chosenArea?: Area
    locale: string
    onChoose: (areaId?: string) => void
    onFind: (areaId: string) => void
}

export const AreaPicker: React.FC<AreaPickerProps> = ({
    firstLevel,
    roots,
    chosenRootId,
    areas,
    chosenArea,
    locale,
    onChoose,
    onFind,
}) => {
    const {t} = useTranslation()
    const levels = useMemo(() => {
        const {compare} = new Intl.Collator(toBCP47(locale), {numeric: true})
        const path = areaPath(chosenArea)
        const firstOptions = roots.length > 0 ? roots : areas.filter(({container}) => !container)

        return [
            {
                container: undefined,
                options: firstOptions as AreaOption[],
                chosenId: chosenRootId ?? path[0]?.id,
            },
            ...path.map((container, index) => ({
                container,
                options: container.inside as AreaOption[],
                chosenId: path[index + 1]?.id,
            })),
        ]
            .map(({options, ...list}, index) => ({
                ...list,
                level: firstLevel + index,
                options: [...options].sort((left, right) => compare(left.label, right.label)),
            }))
            .filter(({options}) => options.length > 0)
    }, [areas, chosenArea, chosenRootId, firstLevel, locale, roots])

    return (
        <ResultsPanel className="seq-results-lookup" sx={{position: {md: "sticky"}, top: 16}}>
            <Stack direction="row" alignItems="center" justifyContent="space-between">
                <Typography className="seq-results-lookup__title" component="h2" variant="h6">
                    {t("resultsPortal.areaLookup.title")}
                </Typography>
                <Button
                    className="seq-results-lookup__clear"
                    variant="secondary"
                    disabled={!chosenRootId && !chosenArea}
                    onClick={() => onChoose()}
                    sx={{
                        "minHeight": 36,
                        "borderRadius": 1,
                        "&.Mui-disabled": {visibility: "hidden"},
                    }}
                >
                    {t("resultsPortal.areaLookup.clear")}
                </Button>
            </Stack>
            {levels.map(({level, container, options, chosenId}) => (
                <TextField
                    key={container?.id ?? "first"}
                    className={`seq-results-lookup__level seq-results-lookup__level--${level}`}
                    select
                    fullWidth
                    size="small"
                    label={t(`resultsPortal.areaLookup.level${level}`, {
                        defaultValue: container
                            ? t("resultsPortal.areaLookup.areaInside", {area: container.label})
                            : t("resultsPortal.areaLookup.area"),
                    })}
                    value={chosenId ?? ""}
                    onChange={({target}) => onChoose(target.value || container?.id)}
                    slotProps={{select: {native: true}, inputLabel: {shrink: true}}}
                    sx={fieldStyle}
                >
                    <option value="">{t("resultsPortal.areaLookup.choose")}</option>
                    {options.map(({id, label}) => (
                        <option key={id} value={id}>
                            {label}
                        </option>
                    ))}
                </TextField>
            ))}
            <Autocomplete
                className="seq-results-lookup__search"
                options={areas}
                value={null}
                disabled={areas.length === 0}
                autoHighlight
                forcePopupIcon={false}
                filterOptions={(options, {inputValue}) => searchAreas(options, inputValue)}
                getOptionKey={({id}) => id}
                getOptionLabel={({label}) => label}
                onChange={(_, found) => found && onFind(found.id)}
                noOptionsText={t("resultsPortal.areaLookup.noMatches")}
                slotProps={{popper: {className: "seq-results-lookup__matches"}}}
                renderOption={({key, ...props}, {label, container}) => (
                    <Box key={key} component="li" {...props}>
                        <Box>
                            {label}
                            <Typography
                                className="seq-results-lookup__match-path"
                                variant="caption"
                                color="text.secondary"
                                sx={{display: "block"}}
                            >
                                {pathLabel(container)}
                            </Typography>
                        </Box>
                    </Box>
                )}
                renderInput={(params) => (
                    <TextField
                        {...params}
                        size="small"
                        sx={fieldStyle}
                        label={t("resultsPortal.areaLookup.search")}
                        helperText={
                            roots.length > 0 && !chosenRootId
                                ? t("resultsPortal.areaLookup.chooseFirst")
                                : undefined
                        }
                    />
                )}
            />
        </ResultsPanel>
    )
}
