// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {useEffect, useState} from "react"
import {useTranslation} from "react-i18next"
import {intlLocale, useFormatCount} from "@/services/messagingFormat"
import {
    ETaskProgressState,
    getProgressAgeMs,
    getTaskProgressState,
    isTaskRunning,
    parseTaskProgress,
    toWholeMinutes,
} from "@/services/taskProgress"

const TICK_MS = 1000

export interface ITaskProgressView {
    state: ETaskProgressState
    /** 0-100, absent when the total is not known. */
    percentage?: number
    /** "47%" */
    percentageText?: string
    /** "Uploading ballot files" */
    message?: string
    /** "38,400 of 154,000 files" or "41,200 voters so far" */
    counts?: string
    /** "Updated 1 second ago", only while the task runs */
    updated?: string
    /** The message in one line, with the counts or for how long nothing changed. */
    summary: string
}

const formatPercentage = (percentage: number, language?: string): string =>
    new Intl.NumberFormat(intlLocale(language), {style: "percent"}).format(percentage / 100)

/** Milliseconds since the progress changed, counted here every second while `active`. */
const useProgressAgeMs = (updatedAt: string | undefined, active: boolean): number | undefined => {
    const [now, setNow] = useState(() => Date.now())
    const [seen, setSeen] = useState<{updatedAt?: string; changedAtMs?: number}>({updatedAt})

    if (updatedAt !== seen.updatedAt) {
        // The first value may be old: only a later one is a change that happened now.
        const isChange = Boolean(updatedAt && seen.updatedAt)
        setSeen({updatedAt, changedAtMs: isChange ? Date.now() : undefined})
    }

    useEffect(() => {
        if (!active) {
            return
        }
        const timer = setInterval(() => setNow(Date.now()), TICK_MS)

        return () => clearInterval(timer)
    }, [active])

    return getProgressAgeMs(updatedAt, seen.changedAtMs, now)
}

/** Everything the portal says about a task's progress, in the user's language. */
export const useTaskProgress = (status: unknown, value: unknown): ITaskProgressView => {
    const {t, i18n} = useTranslation()
    const formatCount = useFormatCount()
    const progress = parseTaskProgress(value)
    const ageMs = useProgressAgeMs(progress?.updated_at, Boolean(progress) && isTaskRunning(status))
    const state = getTaskProgressState(status, progress, ageMs)

    if (!progress || state === ETaskProgressState.NONE) {
        return {state, summary: ""}
    }

    const {percentage, done, total, unit} = progress
    const {key, text = ""} = progress.message ?? {}
    const message = key
        ? String(t(`tasksScreen.progress.${key}`, {defaultValue: text}))
        : text || undefined
    const countText = (withUnit: boolean): string | undefined => {
        if (done === undefined) {
            return undefined
        }
        const count = total === undefined ? "soFar" : "ofTotal"

        return String(
            t(`tasksScreen.progress.${count}${withUnit ? "WithUnit" : ""}`, {
                done: formatCount(done),
                total: total === undefined ? undefined : formatCount(total),
                unit: unit ? t(`tasksScreen.progress.units.${unit}`, {defaultValue: unit}) : "",
            })
        )
    }
    const minutes = ageMs === undefined ? 0 : toWholeMinutes(ageMs)
    const updated =
        ageMs === undefined || state === ETaskProgressState.FAILED
            ? undefined
            : minutes > 0
              ? String(t("tasksScreen.progress.updatedMinutes", {count: minutes}))
              : String(t("tasksScreen.progress.updatedSeconds", {count: Math.floor(ageMs / 1000)}))
    const detail =
        state === ETaskProgressState.STALE
            ? String(t("tasksScreen.progress.stale", {count: minutes}))
            : countText(false)

    return {
        state,
        percentage,
        percentageText:
            percentage === undefined ? undefined : formatPercentage(percentage, i18n?.language),
        message,
        counts: countText(Boolean(unit)),
        updated,
        summary: [message, detail].filter(Boolean).join(" · "),
    }
}
