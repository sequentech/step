// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useState} from "react"
import {useLazyQuery, useMutation, useQuery} from "@apollo/client"
import {Alert, Box, Button, Drawer, TextField, Typography} from "@mui/material"
import {useTranslation} from "react-i18next"
import {useNotify} from "react-admin"
import {Dialog} from "@sequentech/ui-essentials"
import {IElectionEventStatus} from "@sequentech/ui-core"
import ElectionHeader from "@/components/ElectionHeader"
import {ImportScreen} from "@/components/election-event/import-data/ImportScreen"
import {FormStyles} from "@/components/styles/FormStyles"
import {
    ExportIdpAreaMappingMutation,
    GetIdpAreaMappingsQuery,
    IdpAreaMappingImportMode,
    IdpAreaMappingStorage,
    ImportIdpAreaMappingMutation,
    MatchIdpAreaKeyQuery,
} from "@/gql/graphql"
import {
    EXPORT_IDP_AREA_MAPPING,
    GET_IDP_AREA_MAPPINGS,
    IMPORT_IDP_AREA_MAPPING,
    MATCH_IDP_AREA_KEY,
} from "@/queries/IdpAreaMapping"
import {IPermissions} from "@/types/keycloak"
import {DownloadDocument} from "../User/DownloadDocument"
import {isVotingInProgress, keyFormat} from "./idpAreaMapping"

type Mapping = GetIdpAreaMappingsQuery["get_idp_area_mappings"]["mappings"][number]
type ImportResult = NonNullable<ImportIdpAreaMappingMutation["import_idp_area_mapping"]>

const READ_CONTEXT = {
    headers: {"x-hasura-role": IPermissions.KEYCLOAK_REALM_ATTRIBUTES_READ},
}
const WRITE_CONTEXT = {
    headers: {"x-hasura-role": IPermissions.KEYCLOAK_REALM_ATTRIBUTES_WRITE},
}
const EXPORT_FILE_NAME = "idp-area-mapping.csv"

interface IdpAreaMappingItemProps {
    mapping: Mapping
    electionEventId: string
    canEdit: boolean
    votingInProgress: boolean
    onReplaced: () => void
}

const IdpAreaMappingItem: React.FC<IdpAreaMappingItemProps> = ({
    mapping,
    electionEventId,
    canEdit,
    votingInProgress,
    onReplaced,
}) => {
    const {t} = useTranslation()
    const notify = useNotify()
    const [key, setKey] = useState("")
    const [matchedKey, setMatchedKey] = useState<string>()
    const [exportedDocumentId, setExportedDocumentId] = useState<string | null>(null)
    const [isUploading, setIsUploading] = useState(false)
    const [upload, setUpload] = useState<{documentId: string; sha256: string}>()
    const [checked, setChecked] = useState<ImportResult>()

    const variables = {
        electionEventId,
        idpAlias: mapping.idp_alias,
        mapperId: mapping.mapper_id,
    }

    const [matchKey, {data: match, loading: isMatching, error: matchError}] =
        useLazyQuery<MatchIdpAreaKeyQuery>(MATCH_IDP_AREA_KEY, {
            context: READ_CONTEXT,
            fetchPolicy: "network-only",
        })
    const [exportMapping, {loading: isExporting}] = useMutation<ExportIdpAreaMappingMutation>(
        EXPORT_IDP_AREA_MAPPING,
        {context: READ_CONTEXT}
    )
    const [importMapping, {loading: isImporting}] = useMutation<ImportIdpAreaMappingMutation>(
        IMPORT_IDP_AREA_MAPPING,
        {context: WRITE_CONTEXT}
    )

    const handleMatch = async () => {
        await matchKey({variables: {...variables, key}})
        setMatchedKey(key)
    }

    const handleExport = async () => {
        try {
            const {data} = await exportMapping({variables})
            setExportedDocumentId(data?.export_idp_area_mapping?.document_id ?? null)
        } catch (error) {
            console.error(error)
            notify(t("electionEventScreen.idpAreaMapping.exportError"), {type: "error"})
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
            notify(t("electionEventScreen.idpAreaMapping.importError"), {type: "error"})
        }
    }

    const handleCheck = async (documentId: string, sha256: string) => {
        const file = {documentId, sha256}
        setChecked(await runImport(file, IdpAreaMappingImportMode.Validate))
        setUpload(file)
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
            setMatchedKey(undefined)
            notify(t("electionEventScreen.idpAreaMapping.importSuccess"), {type: "success"})
            onReplaced()
        }
    }

    // A changed key or table makes the last answer wrong.
    const isAnswered = matchedKey === key && !isMatching
    const area = match?.match_idp_area_key
    const hasErrors = !!checked && checked.error_count > 0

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
            {mapping.storage === IdpAreaMappingStorage.Mapper && mapping.key_count > 0 && (
                <Alert severity="info" sx={{marginBottom: 1}}>
                    {t("electionEventScreen.idpAreaMapping.storedInMapper")}
                </Alert>
            )}

            <Box
                sx={{
                    display: "flex",
                    flexWrap: "wrap",
                    gap: 1,
                    alignItems: "center",
                    marginBottom: 1,
                }}
            >
                <TextField
                    size="small"
                    label={String(t("electionEventScreen.idpAreaMapping.key"))}
                    value={key}
                    onChange={(event) => setKey(event.target.value)}
                    className="idp-area-mapping-key"
                    sx={{flex: "1 1 200px"}}
                />
                <Button
                    disabled={!key.trim() || isMatching}
                    onClick={handleMatch}
                    className="idp-area-mapping-match"
                    sx={{flexShrink: 0}}
                >
                    {t("electionEventScreen.idpAreaMapping.findArea")}
                </Button>
            </Box>
            {isAnswered && matchError && (
                <FormStyles.ErrorMessage variant="body2">
                    {t("electionEventScreen.idpAreaMapping.matchError")}
                </FormStyles.ErrorMessage>
            )}
            {isAnswered && area && !matchError && (
                <Typography variant="body2" className="idp-area-mapping-area" paragraph>
                    {area.area_id
                        ? `${area.area_name ?? ""} (${area.area_id})`
                        : t("electionEventScreen.idpAreaMapping.noArea")}
                </Typography>
            )}

            <Box sx={{display: "flex", flexWrap: "wrap", gap: 1}}>
                <Button
                    disabled={isExporting || !!exportedDocumentId || !!mapping.error}
                    onClick={handleExport}
                    className="idp-area-mapping-export"
                >
                    {t("electionEventScreen.idpAreaMapping.export")}
                </Button>
                {canEdit && !isUploading && (
                    <Button
                        onClick={() => setIsUploading(true)}
                        className="idp-area-mapping-import"
                    >
                        {t("electionEventScreen.idpAreaMapping.import")}
                    </Button>
                )}
            </Box>
            {exportedDocumentId && (
                <DownloadDocument
                    documentId={exportedDocumentId}
                    electionEventId={electionEventId}
                    fileName={EXPORT_FILE_NAME}
                    onDownload={() => setExportedDocumentId(null)}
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
                            setChecked(undefined)
                        }}
                        doImport={handleCheck}
                        uploadCallback={async () => setChecked(undefined)}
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
                <Typography variant="body1" paragraph>
                    {t("electionEventScreen.idpAreaMapping.confirm.replaces")}
                </Typography>
                {votingInProgress && (
                    <Alert severity="warning">
                        {t("electionEventScreen.idpAreaMapping.confirm.votingInProgress")}
                    </Alert>
                )}
            </Dialog>
        </Box>
    )
}

interface IdpAreaMappingDrawerProps {
    open: boolean
    onClose: () => void
    electionEventId: string
    status?: IElectionEventStatus | null
    canEdit: boolean
}

export const IdpAreaMappingDrawer: React.FC<IdpAreaMappingDrawerProps> = ({
    open,
    onClose,
    electionEventId,
    status,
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
                        votingInProgress={isVotingInProgress(status)}
                        onReplaced={() => refetch()}
                    />
                ))}
            </Box>
        </Drawer>
    )
}
