// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {useEffect, useState} from "react"
import {flushSync} from "react-dom"

/** What tells a screen that the voter is not using the window. */
export enum EWindowLeaveSignals {
    /** The page is hidden: another tab or app is in front, or the screen is locked. */
    VISIBILITY = "visibility",
    /** The page is hidden, or the window has lost the focus to another one. */
    VISIBILITY_AND_FOCUS = "visibility-and-focus",
}

export interface IWindowUse {
    /** The page is visible and, where the focus counts, the window has it. */
    inUse: boolean
    /** How many times the window came back into use while the screen was open. */
    returns: number
}

const isVisible = (): boolean => document.visibilityState !== "hidden"

/** The portal runs inside another page, as the embedded voter preview does. */
export const isFramed = (): boolean => {
    try {
        return window.self !== window.top
    } catch {
        return true
    }
}

const settle =
    (inUse: boolean) =>
    (previous: IWindowUse): IWindowUse =>
        previous.inUse === inUse ? previous : {inUse, returns: previous.returns + (inUse ? 1 : 0)}

/** Whether the voter is using the window, following its visibility and, if asked, its focus. */
export const useWindowUse = (signals: EWindowLeaveSignals): IWindowUse => {
    const tracksFocus = signals === EWindowLeaveSignals.VISIBILITY_AND_FOCUS
    const [use, setUse] = useState<IWindowUse>(() => ({
        inUse: isVisible() && (!tracksFocus || document.hasFocus()),
        returns: 0,
    }))

    useEffect(() => {
        const current = {visible: isVisible(), focused: !tracksFocus || document.hasFocus()}
        const update = () => setUse(settle(current.visible && current.focused))
        // Rendered before the handler returns, so that the next frame the browser paints
        // already has the change: an app switcher may keep that frame as its snapshot.
        const apply = () => flushSync(update)

        const onVisibilityChange = () => {
            current.visible = isVisible()
            apply()
        }
        const onFocusChange = (event: FocusEvent) => {
            if (event.target !== window) {
                return
            }
            current.focused = event.type === "focus"
            apply()
        }
        // A voter who clicks or types is using the window, even if a browser never sent
        // the focus event that should have come first.
        const onInteraction = () => {
            if (current.focused || !isVisible()) {
                return
            }
            current.visible = true
            current.focused = true
            apply()
        }

        document.addEventListener("visibilitychange", onVisibilityChange)
        if (tracksFocus) {
            window.addEventListener("blur", onFocusChange)
            window.addEventListener("focus", onFocusChange)
            window.addEventListener("pointerdown", onInteraction, true)
            window.addEventListener("keydown", onInteraction, true)
        }
        // The page may have been hidden since the first render, or the signals that count
        // may have changed.
        update()
        return () => {
            document.removeEventListener("visibilitychange", onVisibilityChange)
            window.removeEventListener("blur", onFocusChange)
            window.removeEventListener("focus", onFocusChange)
            window.removeEventListener("pointerdown", onInteraction, true)
            window.removeEventListener("keydown", onInteraction, true)
        }
    }, [tracksFocus])

    return use
}
