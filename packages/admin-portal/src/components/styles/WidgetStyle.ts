// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {Paper, Box, Typography, IconButton, Table, TableCell} from "@mui/material"
import {Button} from "react-admin"

import {styled} from "@mui/material/styles"

export const WidgetContainer = styled(Paper)(({theme}) => ({
    display: "flex",
    flexDirection: "column",
    width: 450,
    borderTopLeftRadius: "7px",
    borderTopRightRadius: "7px",
    boxShadow: "0px 5px 5px -3px rgba(0,0,0,0.1)",
}))

export const StackContainer = styled(Box)({
    display: "flex",
    flexDirection: "column",
    position: "fixed",
    bottom: 16,
    right: 16,
    zIndex: 1000,
    gap: "10px",
    maxHeight: "80vh",
    overflowY: "auto",
    padding: "5px",
})

export const HeaderBox = styled(Box)(({theme}) => ({
    "display": "flex",
    "alignItems": "center",
    "gap": "4px",
    "minHeight": "40px",
    "padding": "6px 10px 6px 16px",
    "backgroundColor": theme.palette.customGrey.main,
    "color": theme.palette.common.white,
    "borderTopLeftRadius": "7px",
    "borderTopRightRadius": "7px",
    "cursor": "pointer",
    // Leaves room for the title in one line
    "& .MuiChip-root": {
        fontSize: "12px",
    },
}))

/** The task's name and status, which screen readers find as one heading. */
export const HeaderTitle = styled("h3")({
    display: "flex",
    alignItems: "center",
    gap: "4px",
    flex: 1,
    minWidth: 0,
    margin: 0,
})

export const ProgressBox = styled(Box)({
    padding: "7px 16px",
})

export const TypeTypography = styled(Typography)(({theme}) => ({
    flex: 1,
    minWidth: 0,
    margin: "0px",
    fontSize: "14px",
    lineHeight: "20px",
    fontWeight: "500",
    letterSpacing: "normal",
    overflowWrap: "anywhere",
    color: theme.palette.common.white,
}))

export const StyledIconButton = styled(IconButton)(({theme}) => ({
    "width": 28,
    "height": 28,
    "padding": 0,
    "color": theme.palette.common.white,
    "& svg": {
        fontSize: 20,
    },
    ":hover": {
        backgroundColor: "rgba(255, 255, 255, 0.8)",
        borderRadius: "50%",
        color: "rgba(15, 5, 76, 0.8)",
    },
}))

export const LogsBox = styled(Box)({
    display: "flex",
    flexDirection: "column",
    // The last three lines
    maxHeight: "96px",
    overflowY: "auto",
})

export const LogTypography = styled(Typography)({
    margin: 0,
    padding: "3px 0",
    fontSize: "14px",
    fontWeight: "500",
})

export const ViewTaskTypography = styled(Button)(({theme}) => ({
    "margin": "5px",
    "paddingLeft": "25px",
    "backgroundColor": theme.palette.white,
    "color": theme.palette.brandColor,
    "borderRadius": "6px",
    "border": `1px solid ${theme.palette.brandColor}`,
    "cursor": "pointer",
    "width": "max-content",
    "alignSelf": "flex-end",
    "fontWeight": 400,
    ":hover": {
        backgrkoundColor: theme.palette.brandColor,
        color: theme.palette.white,
    },
}))

export const DownloaButton = styled(Button)(({theme}) => ({
    "margin": "5px",
    "background": theme.palette.brandColor,
    "color": theme.palette.white,
    "borderRadius": "6px",
    "border": `1px solid ${theme.palette.brandColor}`,
    "cursor": "pointer",
    "width": "max-content",
    "alignSelf": "flex-end",
    "fontWeight": 400,
    ":hover": {
        color: theme.palette.brandColor,
        backgroundColor: theme.palette.white,
    },
}))

export const TransparentTable = styled(Table)({
    "backgroundColor": "transparent",
    "& th, & td": {
        borderBottom: "none",
    },
})

interface TransparentTableCellProps {
    isFailed?: boolean
}

export const TransparentTableCell = styled(TableCell, {
    shouldForwardProp: (prop) => prop !== "isFailed",
})<TransparentTableCellProps>(({isFailed}) => ({
    "padding": "6px 0",
    "fontSize": "14px",
    "lineHeight": "20px",
    "letterSpacing": "normal",
    "verticalAlign": "top",
    "overflowWrap": "anywhere",
    "color": isFailed ? "darkred" : "inherit",
    "&.date-col": {
        width: "1%",
        paddingRight: "10px",
        whiteSpace: "nowrap",
    },
}))
