// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

export const MAX_CANDIDATES_REPRESENTED = 5

export const TALLY_RESULTS_PIE_PANEL_WIDTH = 360
export const TALLY_RESULTS_PIE_HEIGHT = 200
// apexcharts' default palette, which these pies used before they drew their own legend.
export const TALLY_RESULTS_PIE_COLORS = ["#008FFB", "#00E396", "#FEB019", "#FF4560", "#775DD0"]
// 18 degrees is 5% of the pie: thinner slices cannot hold their percentage.
export const TALLY_RESULTS_PIE_MIN_LABEL_ANGLE = 18

export const DATA_GRID_INITIAL_STATE = {
    pagination: {
        paginationModel: {
            pageSize: 10,
        },
    },
}

// Winners first: rows without a winning position sort last (see winningPositionComparator).
// Clicking the column header still cycles through descending and the configured order.
export const CANDIDATE_RESULTS_INITIAL_STATE = {
    ...DATA_GRID_INITIAL_STATE,
    sorting: {
        sortModel: [{field: "winningPosition", sort: "asc" as const}],
    },
}

export const DATA_GRID_PAGE_SIZE_OPTIONS = [10, 20, 50, 100]

export const CANDIDATE_CHART_COLORS = [
    "#008FFBFF",
    "#FF0000",
    "#dfdf01ff",
    "#079107ff",
    "#FF8000",
    "#706565ff",
]

export const PREFERENTIAL_ROUND_COLUMN_WIDTH = 320
