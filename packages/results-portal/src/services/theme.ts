// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {createTheme} from "@mui/material"
import type {} from "@mui/x-data-grid/themeAugmentation"
import {theme as platformTheme} from "@sequentech/ui-essentials"

const {breakpoints, palette} = platformTheme
const spacelessText = {marginBlockStart: 0, marginBlockEnd: 0}
const strongTitle = {fontWeight: 700}
const tableHeading = {color: palette.text.secondary, fontWeight: 600}

/** The platform's theme with the brand's colour, bolder titles and tables that fit on phones. */
export const theme = createTheme(platformTheme, {
    palette: {
        primary: palette.augmentColor({color: {main: palette.brandColor}, name: "primary"}),
    },
    shape: {borderRadius: 8},
    typography: {
        body1: spacelessText,
        body2: spacelessText,
        h3: strongTitle,
        h5: strongTitle,
        h6: strongTitle,
    },
    components: {
        MuiDataGrid: {
            styleOverrides: {
                columnHeader: tableHeading,
                columnHeaderTitle: {fontWeight: "inherit"},
            },
        },
        MuiTab: {
            styleOverrides: {
                root: {fontSize: 16, letterSpacing: 0, textTransform: "none"},
            },
        },
        MuiTableCell: {
            styleOverrides: {
                root: {
                    padding: "12px 6px",
                    fontSize: 13,
                    [breakpoints.up("sm")]: {padding: "12px 16px", fontSize: 14},
                },
                head: {...tableHeading, lineHeight: 1.3},
            },
        },
        MuiTextField: {
            styleOverrides: {
                // Phones zoom in on fields with smaller letters.
                root: {"& .MuiInputBase-input": {fontSize: 16, padding: "10px 12px"}},
            },
        },
    },
})
