// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

export const MAX_CANDIDATES_REPRESENTED = 5

export const TALLY_RESULTS_PIE_PANEL_WIDTH = 360
export const TALLY_RESULTS_PIE_HEIGHT = 170

export const DATA_GRID_INITIAL_STATE = {
    pagination: {
        paginationModel: {
            pageSize: 10,
        },
    },
}

export const DATA_GRID_PAGE_SIZE_OPTIONS = [10, 20, 50, 100]

/** In this order, neighbours can be told apart with colour blindness. */
export const CHART_COLORS = [
    "#1F6AD1",
    "#F47230",
    "#00B894",
    "#F2A600",
    "#EE7FAC",
    "#008A17",
    "#6A4CE2",
    "#D93A3B",
]
export const CHART_REST_COLOR = "#BDBDBD"

/** A chart beside its table or, without room for both, above it. */
export const CHART_AND_TABLE_STYLE = {
    display: "flex",
    flexWrap: "wrap",
    alignItems: "flex-start",
    gap: 3,
}
export const CHART_COLUMN_STYLE = {flex: `1 1 ${TALLY_RESULTS_PIE_PANEL_WIDTH}px`, minWidth: 0}
export const TABLE_COLUMN_STYLE = {flex: "999 1 480px", minWidth: 0}

export const PREFERENTIAL_ROUND_COLUMN_WIDTH = {xs: 180, sm: 320}
