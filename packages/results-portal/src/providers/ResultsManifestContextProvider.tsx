// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {createContext, useCallback, useContext, useMemo, useState} from "react"
import {IElectionEventPresentation} from "@sequentech/ui-core"
import {ResultsManifest} from "@/types/results"

interface ResultsManifestContextValue {
    availableLanguages: string[]
    defaultLocale: string
    setManifestLanguageConfig: (
        manifest: Pick<ResultsManifest, "available_languages" | "default_locale"> | undefined
    ) => void
    resetManifestLanguageConfig: () => void
    /** Undefined until the event is known. */
    eventPresentation?: Partial<IElectionEventPresentation>
    setEventPresentation: (presentation?: Partial<IElectionEventPresentation>) => void
}

const DEFAULT_LANGUAGE_CONFIG = {
    availableLanguages: ["en"],
    defaultLocale: "en",
}

const normalizeLanguageConfig = (
    availableLanguages: string[] | undefined,
    defaultLocale: string | undefined
) => {
    const normalizedDefault = defaultLocale?.trim() || "en"
    const languages = Array.from(
        new Set(
            (availableLanguages ?? [])
                .map((language) => language.trim())
                .filter((language) => language.length > 0)
        )
    )

    if (languages.length === 0) {
        languages.push(normalizedDefault)
    }

    return {
        availableLanguages: languages,
        defaultLocale: normalizedDefault,
    }
}

const ResultsManifestContext = createContext<ResultsManifestContextValue>({
    ...DEFAULT_LANGUAGE_CONFIG,
    setManifestLanguageConfig: () => undefined,
    resetManifestLanguageConfig: () => undefined,
    setEventPresentation: () => undefined,
})

export const ResultsManifestContextProvider: React.FC<{children: React.ReactNode}> = ({
    children,
}) => {
    const [languageConfig, setLanguageConfig] = useState(DEFAULT_LANGUAGE_CONFIG)
    const [eventPresentation, setEventPresentation] =
        useState<Partial<IElectionEventPresentation>>()

    const setManifestLanguageConfig = useCallback(
        (manifest: Pick<ResultsManifest, "available_languages" | "default_locale"> | undefined) =>
            setLanguageConfig(
                normalizeLanguageConfig(manifest?.available_languages, manifest?.default_locale)
            ),
        []
    )
    const resetManifestLanguageConfig = useCallback(
        () => setLanguageConfig(DEFAULT_LANGUAGE_CONFIG),
        []
    )
    const value = useMemo(
        () => ({
            ...languageConfig,
            setManifestLanguageConfig,
            resetManifestLanguageConfig,
            eventPresentation,
            setEventPresentation,
        }),
        [languageConfig, setManifestLanguageConfig, resetManifestLanguageConfig, eventPresentation]
    )

    return (
        <ResultsManifestContext.Provider value={value}>{children}</ResultsManifestContext.Provider>
    )
}

export const useResultsManifest = () => useContext(ResultsManifestContext)
