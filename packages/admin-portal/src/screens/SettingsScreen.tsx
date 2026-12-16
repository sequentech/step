// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React, {useContext} from "react"
import {Box} from "@mui/system"
import {Resource, useSidebarState} from "react-admin"
import {useTranslation} from "react-i18next"
import {AuthContext} from "@/providers/AuthContextProvider"
import {Tabs} from "@/components/Tabs"
import {HeaderTitle} from "@/components/HeaderTitle"
import {SettingsLanguages} from "@/resources/Settings/SettingsLanguages"
import {SettingsMessaging} from "@/resources/Settings/SettingsMessaging"
import {SettingsVotingChannels} from "@/resources/Settings/SettingsVotingChannel"
import {SettingsElectionsTypes} from "@/resources/Settings/SettingsElectionsTypes"
import {SettingsElectionsTypesCreate} from "@/resources/Settings/SettingsElectionsTypesCreate"
import {IPermissions} from "@/types/keycloak"
import {useTenantStore} from "@/providers/TenantContextProvider"
import {ResourceListStyles} from "@/components/styles/ResourceListStyles"
import {Typography} from "@mui/material"
import {SettingsTrustees} from "@/resources/Settings/SettingsTrustees"
import {SettingsLookAndFeel} from "@/resources/Settings/SettingsLookAndFeel"
import {SettingsIntegrations} from "@/resources/Settings/SettingsIntegrations"
import {SettingsCountries} from "@/resources/Settings/SettingsCountries"
import SettingsLocalization from "@/resources/Settings/SettingsLocalization"
import {SettingsBackupRestore} from "@/resources/Settings/SettingsBackupRestore"
import {SettingsConfigurationPackage} from "@/resources/Settings/SettingsConfigurationPackage"
import {mayApplyPackages} from "@/resources/Settings/configurationPackage"
import {CONFIGURATION_PACKAGE_TAB_ID} from "@/resources/Settings/TenantResetCard"
import {SettingsPreviews} from "@/resources/Settings/SettingsPreviews"
import {SettingsLogs} from "@/resources/Settings/SettingsLogs"
import {PluginSettings} from "@/plugins/PluginSettings"
import {
    ESettingsAccess,
    settingsAccess,
    showsConfiguration,
    showsLogs,
} from "@/services/settingsAccess"

export const SettingsScreen: React.FC = () => {
    const {t} = useTranslation()
    const authContext = useContext(AuthContext)
    const [tenantId] = useTenantStore()
    const access = settingsAccess((permission) =>
        authContext.isAuthorized(true, tenantId, permission)
    )
    const [open] = useSidebarState()

    // Only with every permission the package's sections need, on this tenant.
    const showConfigurationPackage = mayApplyPackages(tenantId, authContext.isAuthorized)

    const showMessaging = authContext.isAuthorized(
        true,
        tenantId,
        IPermissions.MESSAGING_ACCOUNT_READ
    )

    if (access === ESettingsAccess.NONE) {
        return (
            <ResourceListStyles.EmptyBox>
                <Typography variant="h4" paragraph>
                    {t("electionTypeScreen.noPermissions")}
                </Typography>
            </ResourceListStyles.EmptyBox>
        )
    }

    const configurationTabs = [
        {
            label: t("electionTypeScreen.tabs.electionTypes"),
            component: () => (
                <Resource
                    name="sequent_backend_election_type"
                    list={SettingsElectionsTypes}
                    create={SettingsElectionsTypesCreate}
                    edit={SettingsElectionsTypesCreate}
                    show={SettingsElectionsTypesCreate}
                />
            ),
        },
        {
            label: t("electionTypeScreen.tabs.votingChannels"),
            component: () => (
                <Resource name="sequent_backend_tenant" list={SettingsVotingChannels} />
            ),
        },
        ...(showMessaging
            ? [
                  {
                      label: t("messagingAccounts.tab"),
                      component: () => <SettingsMessaging />,
                  },
              ]
            : []),
        {
            label: t("electionTypeScreen.tabs.languages"),
            component: () => <Resource name="sequent_backend_tenant" list={SettingsLanguages} />,
        },
        {
            label: t("electionTypeScreen.tabs.localization"),
            component: () => <Resource name="sequent_backend_tenant" list={SettingsLocalization} />,
        },
        {
            label: t("electionTypeScreen.tabs.integrations"),
            component: () => <Resource name="sequent_backend_tenant" list={SettingsIntegrations} />,
        },
        {
            label: t("electionTypeScreen.tabs.lookAndFeel"),
            component: () => <Resource name="sequent_backend_tenant" list={SettingsLookAndFeel} />,
        },
        {
            label: t("electionTypeScreen.tabs.trustees"),
            component: () => <Resource name="sequent_backend_trustee" list={SettingsTrustees} />,
        },
        {
            label: "Countries",
            component: () => <Resource name="sequent_backend_tenant" list={SettingsCountries} />,
        },
        {
            label: t("electionTypeScreen.tabs.BackupRestore"),
            component: () => (
                <Resource name="sequent_backend_tenant" list={SettingsBackupRestore} />
            ),
        },
        {
            label: t("settings.previewScreen.label"),
            component: () => <Resource name="sequent_backend_preview" list={SettingsPreviews} />,
        },
        {label: t("plugins.title"), component: () => <PluginSettings />},
    ]

    return (
        <Box
            sx={{maxWidth: `calc(100vw - ${open ? "352px" : "96px"})`, bgcolor: "background.paper"}}
            className="settings-box"
        >
            <HeaderTitle
                title={String(t("electionTypeScreen.common.settingTitle"))}
                subtitle={String(t("electionTypeScreen.common.settingSubtitle"))}
            />

            <Tabs
                elements={[
                    ...(showsConfiguration(access) ? configurationTabs : []),
                    ...(showsLogs(access)
                        ? [
                              {
                                  label: t("electionTypeScreen.tabs.logs"),
                                  // The component itself: a re-render of this
                                  // screen (e.g. a token refresh) keeps the
                                  // log's filters, open menus and page.
                                  component: SettingsLogs,
                              },
                          ]
                        : []),
                    // Last, so the tabs before it keep their tabIndex links.
                    ...(showsConfiguration(access) && showConfigurationPackage
                        ? [
                              {
                                  id: CONFIGURATION_PACKAGE_TAB_ID,
                                  label: t("configurationPackage.tab"),
                                  // The component itself, not a new one each
                                  // render: a re-render of this screen keeps
                                  // the tab's state, e.g. a reset in progress.
                                  component: SettingsConfigurationPackage,
                              },
                          ]
                        : []),
                ]}
            />
        </Box>
    )
}
