// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import type {ResourceName} from "../ElectionEvents"

/**
 * Whether a level of the election-event tree needs a hidden anchor in place
 * of its "Add …" row.
 *
 * Tenant styles (the COMELEC look among them) find a nested level of the tree,
 * and draw its indent and tree lines, by the `a.sequent_backend_*` link of that
 * row. A user who may not add an election, contest or candidate, such as an
 * SBEI member, or anyone on the Archived tab, has no such row, so their tree
 * rendered flat. The top level adds with a button and is styled on its own.
 */
export function needsTreeLevelAnchor(resourceName: ResourceName, showsCreateRow: boolean): boolean {
    return !showsCreateRow && resourceName !== "sequent_backend_election_event"
}

/**
 * The hidden row that marks a nested tree level for tenant styles: the same
 * `div > a.<resource name>` shape as the "Add …" row, never shown and out of the
 * accessibility tree. It grants nothing; it is not a link anywhere.
 */
export function TreeLevelAnchor({resourceName}: {resourceName: ResourceName}) {
    return (
        <div aria-hidden="true" style={{display: "none"}} data-testid="tree-level-anchor">
            <a className={`tree-level-anchor ${resourceName}`} tabIndex={-1} />
        </div>
    )
}
