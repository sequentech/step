// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {useMemo} from "react"
import type {CheckboxProps} from "@mui/material"
import {useTheme} from "@mui/material/styles"

export const useDatagridSelectionTheme = () => {
    const parentTheme = useTheme()
    // React-admin still labels the checkbox root; MUI 7 needs the input slot.
    return useMemo(
        () => ({
            ...parentTheme,
            components: {
                ...parentTheme.components,
                MuiCheckbox: {
                    ...parentTheme.components?.MuiCheckbox,
                    defaultProps: {
                        ...parentTheme.components?.MuiCheckbox?.defaultProps,
                        slotProps: {
                            root: {"aria-label": undefined},
                            input: (props: CheckboxProps) => ({
                                ...props.inputProps,
                                "aria-label":
                                    props["aria-label"] ?? props.inputProps?.["aria-label"],
                            }),
                        },
                    },
                },
            },
        }),
        [parentTheme]
    )
}
