// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {styled} from "@mui/material/styles"
import {IconButton, Tooltip} from "@mui/material"
import {adminTheme} from "@sequentech/ui-essentials"
import React from "react"
import {Identifier, RaRecord, useRecordContext} from "react-admin"

/*  
        In the component where you want to use the actions column:
        
        - define the functions and the actions custom column to be showned
        - define teh actions array with the actions to be showned
        - add the ActionsColumn as a column to the list as the final column as a normal one

        Format: {icon: <Icon />, action: (id: Identifier) => void}
    */

export interface Action {
    icon: React.ReactNode
    action: (id: Identifier) => void
    showAction?: (id: Identifier, record: RaRecord<Identifier>) => boolean
    /** Names the icon, in its tooltip and for screen readers */
    label?: string
    className?: string
    saveRecordAction?: (record: RaRecord<Identifier>) => void
    key?: string
}

interface ActionsColumnProps {
    label?: string
    actions: Array<Action>
}

const StyledIconButton = styled(IconButton)`
    color: ${adminTheme.palette.brandColor};
    font-size: 18px;
    margin-left: 8px;
`

export const ActionsColumn: React.FC<ActionsColumnProps> = (props) => {
    const record = useRecordContext()
    const {actions} = props

    const filteredActions = actions.filter(
        (action) => !action.showAction || (record && action.showAction(record.id, record))
    )

    return (
        <>
            {filteredActions.map((action, index) => (
                <Tooltip key={action.key ?? index} title={action.label ?? ""}>
                    <StyledIconButton
                        className={action.className ?? ""}
                        aria-label={action.label}
                        onClick={(event) => {
                            event.stopPropagation()
                            if (record) {
                                action.action(record.id)
                            }
                        }}
                    >
                        {action.icon}
                    </StyledIconButton>
                </Tooltip>
            ))}
        </>
    )
}
