// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

/** "Dec 22, 2026, 6:12:52 PM UTC", in the time zone of the browser. */
export const DATE_TIME_FORMAT: Intl.DateTimeFormatOptions = {dateStyle: "medium", timeStyle: "long"}

/** The date and time in the given language, or as it came if it isn't a date. */
export const formatDateTime = (value: string, language?: string): string => {
    const date = new Date(value)

    return Number.isNaN(date.getTime())
        ? value
        : new Intl.DateTimeFormat(language, DATE_TIME_FORMAT).format(date)
}
