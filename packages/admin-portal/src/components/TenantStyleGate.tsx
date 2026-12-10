// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React, {useContext, useEffect, useRef, useState} from "react"
import {Box, CircularProgress, Typography} from "@mui/material"
import {useGetOne} from "react-admin"
import {useAtomValue, useSetAtom} from "jotai"
import {useTranslation} from "react-i18next"
import {applyConfigurationLanguagePolicy, ITenantSettings, ITenantTheme} from "@sequentech/ui-core"
import {TenantContext} from "@/providers/TenantContextProvider"
import {Sequent_Backend_Tenant} from "@/gql/graphql"
import cssInputLookAndFeel from "@/atoms/css-input-look-and-feel"

/** How long the admin portal waits for the tenant's look before showing anyway. */
export const TENANT_STYLE_TIMEOUT_MS = 8000

const useTenant = () => {
    const {tenantId} = useContext(TenantContext)
    return useGetOne<Sequent_Backend_Tenant>(
        "sequent_backend_tenant",
        {id: tenantId},
        {enabled: !!tenantId}
    )
}

const tenantCss = (tenant?: Sequent_Backend_Tenant): string =>
    (tenant?.annotations as ITenantTheme | undefined)?.css ?? ""

/** Copies the tenant's look-and-feel CSS and language policy into the app. */
export const CustomCssReader: React.FC = () => {
    const {data: tenantData} = useTenant()

    const setAtomValue = useSetAtom(cssInputLookAndFeel)
    const css = useAtomValue(cssInputLookAndFeel)
    useEffect(() => {
        const customCss = tenantCss(tenantData)
        if (css !== customCss) {
            setAtomValue(customCss)
        }
    }, [tenantData?.annotations?.css, setAtomValue, css])

    useEffect(() => {
        const settings = tenantData?.settings
        if (settings) {
            applyConfigurationLanguagePolicy(settings as ITenantSettings)
        }
    }, [tenantData?.settings?.language_conf])

    return <></>
}

/** Neutral full-screen indicator shown while the tenant's look loads. */
export const TenantStyleLoader: React.FC = () => {
    const {t} = useTranslation()
    return (
        <Box
            role="status"
            aria-live="polite"
            sx={{
                position: "fixed",
                inset: 0,
                zIndex: 1300,
                display: "flex",
                flexDirection: "column",
                alignItems: "center",
                justifyContent: "center",
                gap: 2,
                backgroundColor: "#fafafa",
                color: "#616161",
            }}
        >
            <CircularProgress color="inherit" aria-hidden="true" />
            <Typography variant="body2">{t("loadingTenantLook")}</Typography>
        </Box>
    )
}

/**
 * Keeps the admin portal behind a loading indicator until the tenant's
 * look-and-feel CSS is applied, so no screen shows in the default style
 * first. A failed or slow tenant load gives way to the default style.
 * Once shown, the app is never hidden again (e.g. on tenant switch).
 */
export const TenantStyleGate: React.FC<{children: React.ReactNode}> = ({children}) => {
    const {tenantId} = useContext(TenantContext)
    const {data, isPending, isError} = useTenant()
    const css = useAtomValue(cssInputLookAndFeel)
    const [timedOut, setTimedOut] = useState(false)
    const shown = useRef(false)

    useEffect(() => {
        const timer = setTimeout(() => setTimedOut(true), TENANT_STYLE_TIMEOUT_MS)
        return () => clearTimeout(timer)
    }, [])

    if (!tenantId || isError || timedOut || (!isPending && css === tenantCss(data))) {
        shown.current = true
    }

    return (
        <>
            <CustomCssReader />
            {shown.current ? children : <TenantStyleLoader />}
        </>
    )
}
