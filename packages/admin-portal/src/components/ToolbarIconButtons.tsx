// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {Button, Tooltip} from "@mui/material"
import {styled} from "@mui/material/styles"
import {FilterButton, SelectColumnsButton, useTranslate} from "react-admin"
import {useTranslation} from "react-i18next"

const Group = styled("div")`
    display: flex;
    flex-wrap: nowrap;
    justify-content: flex-end;
    width: 100%;
    margin-bottom: 8px;

    & > .toolbar-item {
        display: inline-flex;
        flex: none;
    }

    /* The label stays the button's accessible name, but only its icon shows. */
    &.list-actions .MuiButton-root.MuiButtonBase-root {
        width: 44px;
        min-width: 44px;
        height: 35px;
        min-height: 35px;
        padding: 0 !important;
        font-size: 0 !important;
        color: #0f054c;
        background-color: #fff;
        border: 1px solid #0f054c;
        border-right: none !important;
        border-radius: 0;
        box-shadow: none;
    }
    &.list-actions > .toolbar-item:last-of-type .MuiButton-root.MuiButtonBase-root {
        width: 45px;
        border-right: 1px solid #0f054c !important;
    }
    &.list-actions .MuiButton-root.MuiButtonBase-root:hover {
        color: #0f054c;
        background-color: #ebebf0;
    }
    &.list-actions .MuiButton-root.MuiButtonBase-root.Mui-disabled {
        color: #999;
        background-color: #f5f5f5;
    }
    & .MuiButton-startIcon {
        margin: 0;
    }
    & .MuiButton-root .MuiSvgIcon-root {
        font-size: 20px;
    }
`

/** One row of joined, icon-only buttons, right-aligned; it never wraps. */
export const ToolbarButtonGroup: React.FC<React.PropsWithChildren<{className?: string}>> = ({
    className = "",
    children,
}) => {
    const {t} = useTranslation()
    return (
        <Group
            className={`list-actions ${className}`.trim()}
            role="group"
            aria-label={String(t("common.label.actions"))}
        >
            {children}
        </Group>
    )
}

/**
 * The tooltip of a toolbar button, above it so that it doesn't cover its menu.
 * It listens on a wrapper, as a disabled button gets no mouse events.
 */
const ToolbarTooltip: React.FC<{title: React.ReactNode; children: React.ReactNode}> = ({
    title,
    children,
}) => (
    <Tooltip title={title} placement="top">
        {/* The button has its own name: the tooltip must not name the wrapper too. */}
        <span className="toolbar-item" aria-label={undefined}>
            {children}
        </span>
    </Tooltip>
)

interface ToolbarIconButtonProps {
    /** What the button does: its tooltip and its accessible name */
    label: string
    icon: React.ReactNode
    onClick: (event: React.MouseEvent<HTMLButtonElement>) => void
    className?: string
    disabled?: boolean
    /** Why it is disabled, when known; added to the tooltip */
    disabledReason?: string
    /** Whether the menu it opens is open; only for a button with a menu */
    menuOpen?: boolean
}

/** An icon-only button of a {@link ToolbarButtonGroup}. */
export const ToolbarIconButton: React.FC<ToolbarIconButtonProps> = ({
    label,
    icon,
    onClick,
    className,
    disabled = false,
    disabledReason,
    menuOpen,
}) => (
    <ToolbarTooltip
        title={
            disabled && disabledReason ? (
                <>
                    <div>{label}</div>
                    <div>{disabledReason}</div>
                </>
            ) : (
                label
            )
        }
    >
        <Button
            className={className}
            size="small"
            aria-label={label}
            aria-haspopup={menuOpen === undefined ? undefined : "menu"}
            aria-expanded={menuOpen}
            disabled={disabled}
            onClick={onClick}
        >
            {icon}
        </Button>
    </ToolbarTooltip>
)

/** react-admin's Columns button as an icon of a {@link ToolbarButtonGroup}. */
export const ToolbarColumnsButton: React.FC = () => {
    const {t} = useTranslation()
    return (
        <ToolbarTooltip title={String(t("publish.action.chooseColumns"))}>
            <SelectColumnsButton />
        </ToolbarTooltip>
    )
}

/** react-admin's Add filter button as an icon of a {@link ToolbarButtonGroup}. */
export const ToolbarFilterButton: React.FC = () => {
    const translate = useTranslate()
    return (
        <ToolbarTooltip title={translate("ra.action.add_filter")}>
            <FilterButton />
        </ToolbarTooltip>
    )
}
