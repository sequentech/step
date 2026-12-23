// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {Header, adminTheme} from "@sequentech/ui-essentials"
import React, {useContext, useEffect, useState} from "react"
import {AppBar, useGetOne} from "react-admin"
import {AuthContext} from "../providers/AuthContextProvider"
import {
    getValueFromCookie,
    ITenantSettings,
    ITenantTheme,
    setCookie,
    USER_LANGUAGE_COOKIE_NAME,
} from "@sequentech/ui-core"
import {SettingsContext, displayedAppVersion} from "@/providers/SettingsContextProvider"
import {TenantContext} from "@/providers/TenantContextProvider"
import {Sequent_Backend_Election, Sequent_Backend_Tenant} from "@/gql/graphql"
import SequentLogo from "@sequentech/ui-essentials/public/Sequent_logo.svg"
import BlankLogoImg from "@sequentech/ui-essentials/public/blank_logo.svg"
import {useMatch} from "react-router-dom"
import {WaitingForMySignature} from "@/resources/ElectionEvent/Signatures/WaitingForMySignature"

export const CustomAppBar: React.FC = () => {
    const authContext = useContext(AuthContext)
    const eventRoute = useMatch("/sequent_backend_election_event/:eventId/*")
    // A Post's pages (where its officials start and sign its actions) belong to
    // its event too: the waiting requests show there as well.
    const electionRoute = useMatch("/sequent_backend_election/:electionId/*")
    const electionId = eventRoute ? undefined : electionRoute?.params.electionId
    const {data: election} = useGetOne<Sequent_Backend_Election>(
        "sequent_backend_election",
        {id: electionId ?? ""},
        {enabled: !!electionId && electionId !== "create"}
    )
    const eventId =
        eventRoute?.params.eventId ?? (electionId ? election?.election_event_id : undefined)
    const {globalSettings} = useContext(SettingsContext)
    const {tenantId, tenant, setTenant} = useContext(TenantContext)
    const {data: tenantData} = useGetOne<Sequent_Backend_Tenant>("sequent_backend_tenant", {
        id: tenantId,
    })

    const [isFetching, setIsFetching] = useState(true)

    useEffect(() => {
        if (tenantData) {
            setTenant(tenantData)
            setIsFetching(false)
        }
    }, [tenantData])

    const langList = (tenant?.settings as ITenantSettings | undefined)?.language_conf
        ?.enabled_language_codes ?? ["en"]

    const [logoUrl, setLogoUrl] = useState<string | undefined | null>(
        (tenant?.annotations as ITenantTheme | undefined)?.logo_url
    )

    const [logoImg, setLogoImg] = useState<string | undefined>(BlankLogoImg)

    useEffect(() => {
        setLogoImg(logoUrl ?? BlankLogoImg)
    }, [])

    /*  When tenant annotations column is empty annotations.logo_url will be 
        undefined and in that case Sequent logo must be shown.
        But while data isn't fetched yet annotations.logo_url is also undefined 
        and a blank logo must be shown.
    */
    useEffect(() => {
        const newLogoState = (tenant?.annotations as ITenantTheme | undefined)?.logo_url
        setLogoUrl(newLogoState)
        if (!isFetching) {
            setLogoImg(newLogoState ?? SequentLogo)
        }
    }, [(tenant?.annotations as ITenantTheme | undefined)?.logo_url, logoUrl, isFetching])

    const onChangeLanguage = (lang: string) => {
        if (getValueFromCookie(USER_LANGUAGE_COOKIE_NAME) !== lang) {
            setCookie(USER_LANGUAGE_COOKIE_NAME, lang)
        }
    }

    return (
        <AppBar
            toolbar={<></>}
            position="static"
            sx={{
                "backgroundColor": adminTheme.palette.lightBackground,
                "color": "black",
                "& .MuiContainer-root.MuiContainer-maxWidthLg": {
                    maxWidth: "unset",
                },
                "& .header-class": {flex: 1, minWidth: 0},
                "& .header-logo-link": {minWidth: 0},
                "& .header-logo": {maxWidth: "100%"},
                "& .header-logo img": {objectFit: "contain !important"},
                "& .header-actions": {gap: {xs: 1, lg: "31px"}},
                "boxShadow": "unset",
            }}
        >
            <Header
                appVersion={{main: displayedAppVersion(globalSettings)}}
                appHash={{main: globalSettings.APP_HASH}}
                userProfile={{
                    firstName: authContext.firstName,
                    username: authContext.username,
                    email: authContext.email,
                    openLink: authContext.openProfileLink,
                }}
                logoutFn={authContext.isAuthenticated ? authContext.logout : undefined}
                languagesList={langList}
                logoUrl={logoImg}
                onChangeLanguage={onChangeLanguage}
                actions={
                    eventId && eventId !== "create" ? (
                        <WaitingForMySignature
                            key={eventId}
                            electionEventId={eventId}
                            presentation="header"
                        />
                    ) : undefined
                }
            />
        </AppBar>
    )
}
