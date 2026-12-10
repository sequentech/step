// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {Layout, LayoutProps, SidebarClasses} from "react-admin"
import {CustomAppBar} from "./CustomAppBar"
import {CustomMenu} from "./CustomMenu"
import {CustomSidebar} from "./menu/CustomSidebar"
import {TenantStyleGate} from "./TenantStyleGate"
import {ImportDataDrawer} from "./election-event/import-data/ImportDataDrawer"
import {CreateElectionEventProvider} from "@/providers/CreateElectionEventContextProvider"
import {CreateDataDrawer} from "./election-event/create/CreateElectionEventDrawer"

import {SigningProvider} from "./signing/SigningProvider"
import {SigningAction} from "@/lib/signing/types"
import type {ISigningPanelData} from "@/lib/signing/api"
import {ManualVerificationCompletion} from "@/resources/User/ManualVerification"
import {ClosedVotingCard} from "@/resources/Publish/ClosedVotingCard"
import {
    ReportCompletionActions,
    TransmissionCompletionActions,
} from "@/resources/Reports/ReportSigning"

/** What a completed request of each protected action shows in its panel. */
const signingCompletionActions = {
    [SigningAction.AuthorizeManualVerification]: (data: ISigningPanelData) => (
        <ManualVerificationCompletion key={data.request.id} data={data} />
    ),
    [SigningAction.TransmitResults]: (data: ISigningPanelData) => (
        <TransmissionCompletionActions data={data} />
    ),
    [SigningAction.CloseVoting]: (data: ISigningPanelData) => <ClosedVotingCard data={data} />,
    [SigningAction.GenerateElectionReturns]: (data: ISigningPanelData) => (
        <ReportCompletionActions data={data} />
    ),
    [SigningAction.GenerateReports]: (data: ISigningPanelData) => (
        <ReportCompletionActions data={data} />
    ),
    [SigningAction.GenerateVvpat]: (data: ISigningPanelData) => (
        <ReportCompletionActions data={data} />
    ),
}

const SequentSidebar = (props: any) => {
    return (
        <CreateElectionEventProvider>
            <CustomSidebar {...props}>
                <CustomMenu {...props} classes={SidebarClasses} />
            </CustomSidebar>
            <CreateDataDrawer />
            <ImportDataDrawer
                title="electionEventScreen.import.eetitle"
                subtitle="electionEventScreen.import.eesubtitle"
                paragraph={"electionEventScreen.import.electionEventParagraph"}
            />
        </CreateElectionEventProvider>
    )
}

export const CustomLayout: React.FC<LayoutProps> = (props) => (
    <SigningProvider completionActions={signingCompletionActions}>
        <TenantStyleGate>
            <Layout
                {...props}
                sx={{
                    "width": "100%",
                    "& .MuiPaper-root.RaSidebar-paper, & .MuiPaper-root.MuiAppBar-root": {
                        top: "0",
                        position: "sticky",
                        zIndex: 100,
                    },
                    "& .MuiToolbar-root": {
                        minHeight: "unset",
                    },
                    "& .RaList-main": {
                        width: "50%",
                    },
                }}
                appBar={CustomAppBar}
                // sidebar={withCreateElectionEventProvider(SequentSidebar)}
                sidebar={SequentSidebar}
            />
        </TenantStyleGate>
    </SigningProvider>
)
