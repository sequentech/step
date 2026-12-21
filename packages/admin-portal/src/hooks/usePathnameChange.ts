// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {useEffect, useRef} from "react"
import {useLocation} from "react-router-dom"

/** Calls `onChange` after the router's pathname changes. Mounting, or
 * mounting again at the same pathname, is no change. */
export function usePathnameChange(onChange: () => void): void {
    const {pathname} = useLocation()
    const previous = useRef(pathname)
    useEffect(() => {
        if (previous.current === pathname) return
        previous.current = pathname
        onChange()
    }, [pathname, onChange])
}
