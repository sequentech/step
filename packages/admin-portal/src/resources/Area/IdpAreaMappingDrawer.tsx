// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useRef, useState} from "react"
import {useMutation, useQuery} from "@apollo/client"
import {Alert, Box, Button, Drawer, Typography} from "@mui/material"
import {useTranslation} from "react-i18next"
import {useNotify} from "react-admin"
import {Dialog} from "@sequentech/ui-essentials"
import ElectionHeader from "@/components/ElectionHeader"
import {ImportScreen} from "@/components/election-event/import-data/ImportScreen"
import {FormStyles} from "@/components/styles/FormStyles"
import {
    ExportIdpAreaMappingMutation,
    GetIdpAreaMappingsQuery,
    IdpAreaMappingExportContent,
    IdpAreaMappingImportMode,
    IdpAreaMappingStorage,
    ImportIdpAreaMappingMutation,
} from "@/gql/graphql"
import {
    EXPORT_IDP_AREA_MAPPING,
    GET_IDP_AREA_MAPPINGS,
    IMPORT_IDP_AREA_MAPPING,
} from "@/queries/IdpAreaMapping"
import {getGraphQLActionErrorReason, hasGraphQLActionErrorCode} from "@/services/graphqlActionError"
import {IPermissions} from "@/types/keycloak"
import {DownloadDocument} from "../User/DownloadDocument"
import {keyFormat} from "./idpAreaMapping"

type Mapping = GetIdpAreaMappingsQuery["get_idp_area_mappings"]["mappings"][number]
type ImportResult = NonNullable<ImportIdpAreaMappingMutation["import_idp_area_mapping"]>

const READ_CONTEXT = {
    headers: {"x-hasura-role": IPermissions.KEYCLOAK_REALM_ATTRIBUTES_READ},
}
const WRITE_CONTEXT = {
    headers: {"x-hasura-role": IPermissions.KEYCLOAK_REALM_ATTRIBUTES_WRITE},
}
const EXPORT_FILE_NAMES: Record<IdpAreaMappingExportContent, string> = {
    [IdpAreaMappingExportContent.Mapping]: "idp-area-mapping.csv",
    [IdpAreaMappingExportContent.UnmappedAreas]: "idp-areas-without-key.csv",
}
const REFUSED_ERROR_CODE = "IdpAreaMappingRefused"

/** The message of a failed action, with the reason when the admin can fix it. */
const withReason = (message: string, error: unknown): string => {
    const reason =
        hasGraphQLActionErrorCode(error, REFUSED_ERROR_CODE) && getGraphQLActionErrorReason(error)
    return reason ? `${message}: ${reason}` : message
}

interface IdpAreaMappingItemProps {
    mapping: Mapping
    electionEventId: string
    canEdit: boolean
    onReplaced: () => Promise<unknown>
}

const IdpAreaMappingItem: React.FC<IdpAreaMappingItemProps> = ({
    mapping,
    electionEventId,
    canEdit,
    onReplaced,
}) => {
    const {t} = useTranslation()
    const notify = useNotify()
    const [exported, setExported] = useState<{documentId: string; fileName: string}>()
    const [isUploading, setIsUploading] = useState(false)
    const [upload, setUpload] = useState<{documentId: string; sha256: string}>()
    const [checked, setChecked] = useState<ImportResult>()
    const checkingDocumentId = useRef<string | null>(null)

    const variables = {
        electionEventId,
        idpAlias: mapping.idp_alias,
        mapperId: mapping.mapper_id,
    }

    const [exportMapping, {loading: isExporting}] = useMutation<ExportIdpAreaMappingMutation>(
        EXPORT_IDP_AREA_MAPPING,
        {context: READ_CONTEXT}
    )
    const [importMapping, {loading: isImporting}] = useMutation<ImportIdpAreaMappingMutation>(
        IMPORT_IDP_AREA_MAPPING,
        {context: WRITE_CONTEXT}
    )

    const handleExport = async (content: IdpAreaMappingExportContent) => {
        try {
            const {data} = await exportMapping({variables: {...variables, content}})
            const documentId = data?.export_idp_area_mapping?.document_id
            setExported(documentId ? {documentId, fileName: EXPORT_FILE_NAMES[content]} : undefined)
        } catch (error) {
            console.error(error)
            notify(withReason(t("electionEventScreen.idpAreaMapping.exportError"), error), {
                type: "error",
            })
        }
    }

    const runImport = async (
        file: {documentId: string; sha256: string},
        mode: IdpAreaMappingImportMode
    ): Promise<ImportResult | undefined> => {
        try {
            const {data} = await importMapping({variables: {...variables, ...file, mode}})
            return data?.import_idp_area_mapping ?? undefined
        } catch (error) {
            console.error(error)
            notify(withReason(t("electionEventScreen.idpAreaMapping.importError"), error), {
                type: "error",
            })
        }
    }

    const handleCheck = async (documentId: string, sha256: string) => {
        const file = {documentId, sha256}
        checkingDocumentId.current = documentId
        const result = await runImport(file, IdpAreaMappingImportMode.Validate)
        // Another file was selected, or the import was cancelled.
        if (checkingDocumentId.current !== documentId) {
            return
        }
        setChecked(result)
        setUpload(file)
    }

    const discardCheck = () => {
        checkingDocumentId.current = null
        setUpload(undefined)
        setChecked(undefined)
    }

    const handleConfirm = async (confirmed: boolean) => {
        const file = upload
        setUpload(undefined)
        if (!confirmed || !file) {
            setChecked(undefined)
            return
        }
        const result = await runImport(file, IdpAreaMappingImportMode.Apply)
        setChecked(result)
        if (result?.applied) {
            setIsUploading(false)
            setChecked(undefined)
            notify(t("electionEventScreen.idpAreaMapping.importSuccess"), {type: "success"})
            try {
                await onReplaced()
            } catch (error) {
                console.error(error)
                notify(t("electionEventScreen.idpAreaMapping.loadError"), {type: "error"})
            }
        }
    }

    const hasErrors = !!checked && checked.error_count > 0
    const isInMapper = mapping.storage === IdpAreaMappingStorage.Mapper && mapping.key_count > 0
    const unlistedAreas = mapping.unmapped_area_count - mapping.unmapped_areas.length

    return (
        <Box
            className="idp-area-mapping"
            sx={{border: 1, borderColor: "divider", borderRadius: 1, padding: 2, marginBottom: 2}}
        >
            <Typography variant="h6">
                {mapping.idp_alias} / {mapping.mapper_name}
            </Typography>
            <Typography variant="body2">
                {t("electionEventScreen.idpAreaMapping.keyFormat")}{" "}
                <code>{keyFormat(mapping)}</code>
            </Typography>
            <Typography variant="body2" paragraph>
                {t("electionEventScreen.idpAreaMapping.summary", {
                    keys: mapping.key_count,
                    areas: mapping.mapped_area_count,
                    unmapped: mapping.unmapped_area_count,
                })}
            </Typography>
            {!mapping.error && mapping.unmapped_areas.length > 0 && (
                <Typography variant="body2" paragraph className="idp-area-mapping-unmapped">
                    {t("electionEventScreen.idpAreaMapping.unmappedAreas", {
                        areas: mapping.unmapped_areas.join(", "),
                    })}
                    {unlistedAreas > 0 &&
                        ` ${t("electionEventScreen.idpAreaMapping.moreAreas", {
                            areas: unlistedAreas,
                        })}`}
                </Typography>
            )}
            {!mapping.realm_tables_supported && (
                <Alert severity="warning" sx={{marginBottom: 1}}>
                    {t("electionEventScreen.idpAreaMapping.keycloakTooOld")}
                </Alert>
            )}
            {mapping.error && (
                <Alert severity="error" sx={{marginBottom: 1}}>
                    {t("electionEventScreen.idpAreaMapping.invalidTable", {error: mapping.error})}
                </Alert>
            )}
            {mapping.unknown_area_count > 0 && (
                <Alert severity="warning" sx={{marginBottom: 1}}>
                    {t("electionEventScreen.idpAreaMapping.unknownAreas", {
                        areas: mapping.unknown_area_count,
                    })}
                </Alert>
            )}
            {isInMapper && mapping.realm_tables_supported && (
                <Alert severity="info" sx={{marginBottom: 1}}>
                    {t("electionEventScreen.idpAreaMapping.storedInMapper")}
                </Alert>
            )}

            <Box sx={{display: "flex", flexWrap: "wrap", gap: 1}}>
                <Button
                    disabled={isExporting || !!exported || !!mapping.error}
                    onClick={() => handleExport(IdpAreaMappingExportContent.Mapping)}
                    className="idp-area-mapping-export"
                >
                    {t("electionEventScreen.idpAreaMapping.export")}
                </Button>
                {mapping.unmapped_area_count > 0 && (
                    <Button
                        disabled={isExporting || !!exported || !!mapping.error}
                        onClick={() => handleExport(IdpAreaMappingExportContent.UnmappedAreas)}
                        className="idp-area-mapping-export-unmapped"
                    >
                        {t("electionEventScreen.idpAreaMapping.exportUnmapped")}
                    </Button>
                )}
                {canEdit && !isUploading && (
                    <Button
                        disabled={!mapping.realm_tables_supported}
                        onClick={() => setIsUploading(true)}
                        className="idp-area-mapping-import"
                    >
                        {t("electionEventScreen.idpAreaMapping.import")}
                    </Button>
                )}
            </Box>
            {exported && (
                <DownloadDocument
                    documentId={exported.documentId}
                    electionEventId={electionEventId}
                    fileName={exported.fileName}
                    onDownload={() => setExported(undefined)}
                    withProgress
                />
            )}

            {isUploading && (
                <Box sx={{marginTop: 2}}>
                    <Typography variant="body2" paragraph>
                        {t("electionEventScreen.idpAreaMapping.fileFormat")}
                    </Typography>
                    <ImportScreen
                        doCancel={() => {
                            setIsUploading(false)
                            discardCheck()
                        }}
                        doImport={handleCheck}
                        onFileSelected={discardCheck}
                        disableImport={isImporting}
                        errors={null}
                    />
                    {hasErrors && (
                        <Alert severity="error" className="idp-area-mapping-errors">
                            {t("electionEventScreen.idpAreaMapping.fileErrors", {
                                errors: checked.error_count,
                            })}
                            <ul>
                                {checked.errors.map((error, index) => (
                                    <li key={index}>
                                        {error.line
                                            ? `${t("electionEventScreen.idpAreaMapping.line", {
                                                  line: error.line,
                                              })} `
                                            : ""}
                                        {t(
                                            `electionEventScreen.idpAreaMapping.errors.${error.kind}`,
                                            {value: error.value}
                                        )}
                                    </li>
                                ))}
                            </ul>
                        </Alert>
                    )}
                </Box>
            )}

            <Dialog
                variant="warning"
                open={!!upload && !!checked && !hasErrors}
                ok={String(t("electionEventScreen.idpAreaMapping.confirm.ok"))}
                cancel={String(t("common.label.cancel"))}
                title={String(t("electionEventScreen.idpAreaMapping.confirm.title"))}
                handleClose={handleConfirm}
            >
                <Typography variant="body1" paragraph>
                    {t("electionEventScreen.idpAreaMapping.summary", {
                        keys: checked?.key_count,
                        areas: checked?.mapped_area_count,
                        unmapped: checked?.unmapped_area_count,
                    })}
                </Typography>
                {checked?.changes && (
                    <Typography variant="body1" paragraph className="idp-area-mapping-changes">
                        {t("electionEventScreen.idpAreaMapping.confirm.changes", {
                            added: checked.changes.added_key_count,
                            removed: checked.changes.removed_key_count,
                            moved: checked.changes.moved_key_count,
                        })}
                    </Typography>
                )}
                <Typography variant="body1" paragraph>
                    {t("electionEventScreen.idpAreaMapping.confirm.replaces")}
                </Typography>
                {mapping.storage === IdpAreaMappingStorage.Mapper && (
                    <Alert severity="warning" sx={{marginBottom: 1}}>
                        {t("electionEventScreen.idpAreaMapping.confirm.everyKeycloakNode")}
                    </Alert>
                )}
                <Alert severity="warning">
                    {t("electionEventScreen.idpAreaMapping.confirm.loggedInVoters")}
                </Alert>
            </Dialog>
        </Box>
    )
}

interface IdpAreaMappingDrawerProps {
    open: boolean
    onClose: () => void
    electionEventId: string
    canEdit: boolean
}

export const IdpAreaMappingDrawer: React.FC<IdpAreaMappingDrawerProps> = ({
    open,
    onClose,
    electionEventId,
    canEdit,
}) => {
    const {t} = useTranslation()
    const {data, loading, error, refetch} = useQuery<GetIdpAreaMappingsQuery>(
        GET_IDP_AREA_MAPPINGS,
        {
            variables: {electionEventId},
            skip: !open,
            fetchPolicy: "network-only",
            context: READ_CONTEXT,
        }
    )
    const mappings = data?.get_idp_area_mappings.mappings ?? []

    return (
        <Drawer
            anchor="right"
            open={open}
            onClose={onClose}
            sx={{"& .MuiDrawer-paper": {width: {xs: "100%", md: "50%"}}}}
        >
            <Box sx={{padding: "16px"}}>
                <ElectionHeader
                    title="electionEventScreen.idpAreaMapping.title"
                    subtitle="electionEventScreen.idpAreaMapping.subtitle"
                />
                {loading && <FormStyles.ShowProgress />}
                {error && (
                    <FormStyles.ErrorMessage variant="body2">
                        {t("electionEventScreen.idpAreaMapping.loadError")}
                    </FormStyles.ErrorMessage>
                )}
                {data && mappings.length === 0 && (
                    <Typography variant="body1">
                        {t("electionEventScreen.idpAreaMapping.empty")}
                    </Typography>
                )}
                {mappings.map((mapping) => (
                    <IdpAreaMappingItem
                        key={mapping.mapper_id}
                        mapping={mapping}
                        electionEventId={electionEventId}
                        canEdit={canEdit}
                        onReplaced={() => refetch()}
                    />
                ))}
                <Button onClick={onClose} className="idp-area-mapping-close">
                    {t("common.label.close")}
                </Button>
            </Box>
        </Drawer>
    )
}
