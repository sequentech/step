// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {Box, CircularProgress, Menu, MenuItem, PopoverActions} from "@mui/material"
import React, {useCallback, useContext, useRef, useState} from "react"
import {useTranslation} from "react-i18next"
import {EXPORT_FORMATS} from "./constants"
import {FetchDocumentQuery} from "@/gql/graphql"
import {styled} from "@mui/material/styles"
import {theme} from "@sequentech/ui-essentials"
import {downloadUrl} from "@sequentech/ui-core"
import {ALL_AREAS_PREFIX, EExportFormat, IResultDocuments} from "@/types/results"
import {useQuery} from "@apollo/client"
import {FETCH_DOCUMENT} from "@/queries/FetchDocument"
import {MiruExport} from "../MiruExport"
import {SettingsContext} from "@/providers/SettingsContextProvider"
import {ETallyType, ETallyTypeCssClass} from "@/types/ceremonies"
import {notDeepEqual} from "assert"
import {StyledAppAtom} from "@/components/StyledAppAtom"
import {ETemplateType} from "@/types/templates"
import {GenerateReport} from "./GenerateReport"
import {GeneratePDF} from "./GeneratePdf"
import {GenerateResultsXlsx} from "./GenerateResultsXlsx"
import {ExportMenuItem} from "./ExportMenuItem"
import {ReportRequestLinks} from "@/resources/Reports/ReportSigning"
import {getExportDocumentId} from "./exportDocuments"

interface PerformDownloadProps {
    onDownload: () => void
    fileName: string
    documentId: string
    electionEventId: string
}

let downloading = false

const PerformDownload: React.FC<PerformDownloadProps> = ({
    onDownload,
    fileName,
    documentId,
    electionEventId,
}) => {
    const {loading, error, data} = useQuery<FetchDocumentQuery>(FETCH_DOCUMENT, {
        variables: {
            electionEventId,
            documentId,
        },
    })

    if (!loading && !error && data?.fetchDocument?.url && !downloading) {
        downloading = true
        downloadUrl(data.fetchDocument.url, fileName).then(() => onDownload())
    }

    return <CircularProgress />
}

export const ExportButton = styled("div")`
    cursor: pointer;
    margin-left: 10px;
    margin-right: 10px;
    padding: 5px 10px;
    background-color: transparent;
    color: ${theme.palette.primary.dark};
    font-size: 14px;
    font-weight: 500;
    line-height: 1.5;
    text-align: center;
    text-transform: uppercase;
    display: flex;
    align-items: center;
    justify-content: center;
    border-radius: 4px;
    &:hover {
        background-color: ${theme.palette.primary.dark};
        color: ${theme.palette.white};
    }
`

interface IDocumentData {
    id: string
    kind: EExportFormat
    name: string
}

export interface IResultDocumentsData {
    documents: IResultDocuments
    name: string
    class_type: string
    class_subtype?: string
}

interface ExportElectionMenuProps {
    buttonTitle?: string
    documentsList: IResultDocumentsData[] | null
    electionEventId: string
    tallySessionId: string
    itemName: string
    tallyType?: string | null
    electionId?: string | null
    miruExportloading?: boolean
    onCreateTransmissionPackage?: (v: {area_id: string; election_id: string}) => void
    tenantId?: string | null
    resultsEventId?: string | null
    /**
     * The event's menu: the type of its tally, whose ballot images and VVPAT
     * of All Posts it offers unless the tally is an initialization report.
     */
    allPostsTallyType?: string | null
}

export const ExportElectionMenu: React.FC<ExportElectionMenuProps> = (props) => {
    const {
        itemName,
        documentsList,
        tallySessionId,
        electionEventId,
        buttonTitle,
        tallyType,
        electionId,
        miruExportloading,
        onCreateTransmissionPackage,
        tenantId,
        resultsEventId,
        allPostsTallyType,
    } = props
    const {globalSettings} = useContext(SettingsContext)
    const {t} = useTranslation()
    const [anchorEl, setAnchorEl] = useState<HTMLElement | null>(null)
    const [isShown, setIsShown] = useState(false)
    const menuActions = useRef<PopoverActions>(null)
    const updateMenuPosition = useCallback(() => menuActions.current?.updatePosition(), [])
    const [performDownload, setPerformDownload] = useState<IDocumentData | null>(null)
    const handleMenu = (event: React.MouseEvent<HTMLElement>) => {
        event.preventDefault()
        event.stopPropagation()
        setAnchorEl(event.currentTarget)
        setIsShown(true)
    }

    const handleClose = useCallback(() => {
        console.log("closing menu")
        setAnchorEl(null)
    }, [])

    const handleExport = (documents: IResultDocuments, format: EExportFormat) => {
        const documentId = getExportDocumentId(documents, format)
        if (!documentId) {
            console.log("handleExport ERROR missing document id")
            return
        }

        console.log("handleExport setPerformDownload")
        let extension = format.replace("_", ".") // for converting tar_gz to tar.gz
        setPerformDownload({
            id: documentId,
            kind: format,
            name: `report.${extension}`,
        })
    }

    const isExportFormatDisabled = (documents: IResultDocuments, format: EExportFormat): boolean =>
        !getExportDocumentId(documents, format)

    // A report the tally holds for its signatures has its results data but
    // no rendering until its signed PDF is released.
    const awaitingSignatures = (documents: IResultDocuments): boolean =>
        (tallyType === ETallyType.ELECTORAL_RESULTS ||
            tallyType === ETallyType.INITIALIZATION_REPORT) &&
        !!documents.json &&
        !documents.html &&
        !documents.pdf

    const getMenuClassName = (
        format: EExportFormat,
        classType: string,
        classSubtype?: string
    ): string => {
        let classes: Array<string> = ["tally-document-item", format, classType]

        if (classSubtype) {
            classes.push(classSubtype)
        }
        if (tallyType) {
            let tally_type_class = ""
            switch (tallyType) {
                case ETallyType.ELECTORAL_RESULTS:
                    tally_type_class = ETallyTypeCssClass[ETallyType.ELECTORAL_RESULTS]
                    break
                case ETallyType.INITIALIZATION_REPORT:
                    tally_type_class = ETallyTypeCssClass[ETallyType.INITIALIZATION_REPORT]
                    break
            }
            classes.push(tally_type_class)
        }

        return classes.join(" ")
    }

    return (
        <div key={itemName}>
            <ExportButton
                aria-label="export election data"
                aria-controls="export-menu"
                aria-haspopup="true"
                onClick={handleMenu}
            >
                <span title={buttonTitle ?? t("common.label.actions")}>
                    {buttonTitle ?? t("common.label.actions")}
                </span>
                {performDownload ? (
                    <PerformDownload
                        onDownload={() => {
                            downloading = false
                            setPerformDownload(null)
                        }}
                        fileName={performDownload.name}
                        documentId={performDownload.id}
                        electionEventId={electionEventId}
                    />
                ) : null}
            </ExportButton>

            <Menu
                id="menu-export-election"
                action={menuActions}
                anchorEl={anchorEl}
                anchorOrigin={{
                    vertical: "bottom",
                    horizontal: "right",
                }}
                keepMounted
                transformOrigin={{
                    vertical: "top",
                    horizontal: "right",
                }}
                sx={{maxWidth: 620}}
                open={Boolean(anchorEl)}
                onClose={handleClose}
                slotProps={{transition: {onExited: () => setIsShown(false)}}}
            >
                <StyledAppAtom>
                    {documentsList?.map((documents) => (
                        <React.Fragment key={documents.class_type + documents.name}>
                            {awaitingSignatures(documents.documents) ? (
                                // The results snapshot never carries the signed PDF: its
                                // request does, live. Once released it downloads; while
                                // waiting it opens with its progress.
                                <ReportRequestLinks
                                    electionEventId={electionEventId}
                                    reportType={tallyType ?? ""}
                                    electionId={electionId}
                                    resultsEventId={resultsEventId}
                                    resultsDocumentId={documents.documents.json}
                                    variant="menu"
                                    onOpen={handleClose}
                                    fallback={
                                        <MenuItem disabled className="tally-document-item awaiting">
                                            {t("signing.results.awaiting", {item: documents.name})}
                                        </MenuItem>
                                    }
                                />
                            ) : null}
                            {EXPORT_FORMATS.map((format) =>
                                isExportFormatDisabled(documents.documents, format.value) ? null : (
                                    <React.Fragment
                                        key={`${documents.class_type}:${documents.name}:${format.value}`}
                                    >
                                        {!format.value.includes(ALL_AREAS_PREFIX) && (
                                            <ExportMenuItem
                                                documents={documents}
                                                className={getMenuClassName(
                                                    format.value,
                                                    documents.class_type,
                                                    documents.class_subtype
                                                )}
                                                formatValue={format.value}
                                                formatLabel={format.label}
                                                handleExport={handleExport}
                                                handleClose={handleClose}
                                            />
                                        )}
                                        {format.value === EExportFormat.HTML ? (
                                            <GeneratePDF
                                                key={documents.name}
                                                documents={documents.documents}
                                                name={documents.name}
                                                electionEventId={electionEventId}
                                                tallySessionId={tallySessionId}
                                                handleClose={handleClose}
                                            />
                                        ) : null}
                                        {tallyType !== ETallyType.INITIALIZATION_REPORT &&
                                            format.value.includes(ALL_AREAS_PREFIX) &&
                                            electionId &&
                                            documents.class_type === "election" && (
                                                <ExportMenuItem
                                                    documents={documents}
                                                    className={getMenuClassName(
                                                        format.value,
                                                        documents.class_type,
                                                        documents.class_subtype
                                                    )}
                                                    formatValue={format.value}
                                                    formatLabel={format.label}
                                                    handleExport={handleExport}
                                                    handleClose={handleClose}
                                                    label={t("tally.exportAllAreas", {
                                                        item: documents.name,
                                                        format: format.label.toUpperCase(),
                                                    })}
                                                />
                                            )}
                                        {tallyType !== ETallyType.INITIALIZATION_REPORT &&
                                            format.value === EExportFormat.ALL_AREAS_HTML &&
                                            electionId &&
                                            documents.class_type === "election" && (
                                                <GeneratePDF
                                                    key={documents.name}
                                                    documents={documents.documents}
                                                    name={documents.name}
                                                    electionEventId={electionEventId}
                                                    tallySessionId={tallySessionId}
                                                    handleClose={handleClose}
                                                    documentTypeToConvertFrom={
                                                        EExportFormat.ALL_AREAS_HTML
                                                    }
                                                    label={t("tally.exportAllAreas", {
                                                        item: documents.name,
                                                        format: EExportFormat.PDF.toUpperCase(),
                                                    })}
                                                />
                                            )}
                                    </React.Fragment>
                                )
                            )}
                        </React.Fragment>
                    ))}
                    {isShown &&
                    globalSettings?.ACTIVATE_MIRU_EXPORT &&
                    tallyType !== ETallyType.INITIALIZATION_REPORT &&
                    onCreateTransmissionPackage &&
                    electionId ? (
                        <MiruExport
                            handleClose={handleClose}
                            electionId={electionId}
                            onCreateTransmissionPackage={onCreateTransmissionPackage}
                            onAreasShown={updateMenuPosition}
                            loading={miruExportloading}
                        />
                    ) : null}
                    {globalSettings?.ACTIVATE_MIRU_EXPORT &&
                    tallyType !== ETallyType.INITIALIZATION_REPORT &&
                    electionId ? (
                        <>
                            <GenerateReport
                                handleClose={handleClose}
                                reportType={ETemplateType.BALLOT_IMAGES}
                                electionEventId={electionEventId}
                                electionId={electionId}
                                tallySessionId={tallySessionId}
                            />
                            <GenerateReport
                                handleClose={handleClose}
                                reportType={ETemplateType.VVPAT}
                                electionEventId={electionEventId}
                                electionId={electionId}
                                tallySessionId={tallySessionId}
                            />
                        </>
                    ) : null}
                    {globalSettings?.ACTIVATE_MIRU_EXPORT &&
                    !electionId &&
                    allPostsTallyType &&
                    allPostsTallyType !== ETallyType.INITIALIZATION_REPORT ? (
                        <>
                            <GenerateReport
                                handleClose={handleClose}
                                reportType={ETemplateType.BALLOT_IMAGES}
                                electionEventId={electionEventId}
                                electionId=""
                                tallySessionId={tallySessionId}
                            />
                            <GenerateReport
                                handleClose={handleClose}
                                reportType={ETemplateType.VVPAT}
                                electionEventId={electionEventId}
                                electionId=""
                                tallySessionId={tallySessionId}
                            />
                        </>
                    ) : null}
                    {tenantId &&
                        resultsEventId &&
                        electionEventId &&
                        documentsList &&
                        documentsList.length > 0 &&
                        documentsList[0].class_type === "event" && (
                            <GenerateResultsXlsx
                                eventName={itemName}
                                electionEventId={electionEventId}
                                tallySessionId={tallySessionId}
                                tenantId={tenantId}
                                handleClose={handleClose}
                                resultsEventId={resultsEventId}
                            />
                        )}
                </StyledAppAtom>
            </Menu>
        </div>
    )
}
