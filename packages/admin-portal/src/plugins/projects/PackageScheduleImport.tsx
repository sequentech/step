// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import React, {useId, useMemo, useRef, useState} from "react"
import {
    Alert,
    Autocomplete,
    Box,
    Button,
    Dialog,
    DialogActions,
    DialogContent,
    DialogTitle,
    Stack,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableRow,
    TextField,
    Typography,
} from "@mui/material"
import moment from "moment-timezone"
import {useTranslation} from "react-i18next"
import {PackageScheduleMode, PackageScheduleRequest, PluginHost, errorMessage} from "../contracts"
import {MAX_TITLE, ScheduleImportResult, SchedulePreview, formatDate} from "./model"

interface Props {
    host: PluginHost
    /** Whether the user may upload a package (document-upload). */
    canUpload?: boolean
    onClose: () => void
    onImported: (projectId: string) => void
}

const sameRequest = (a: PackageScheduleRequest, b: PackageScheduleRequest): boolean =>
    a.document_id === b.document_id &&
    a.applied_task_id === b.applied_task_id &&
    a.name === b.name &&
    a.timezone === b.timezone

/**
 * Plans the schedule of a signed configuration package. The package is
 * uploaded as it is; the server verifies it and takes the schedule, revision
 * and digest from it. Nothing is saved until the previewed import is confirmed.
 */
export const PackageScheduleImport: React.FC<Props> = ({
    host,
    canUpload = true,
    onClose,
    onImported,
}) => {
    const {t} = useTranslation()
    const titleId = useId()
    const zones = useMemo(() => moment.tz.names(), [])
    const [name, setName] = useState("")
    const [timezone, setTimezone] = useState<string | null>(null)
    const [fileName, setFileName] = useState("")
    const [documentId, setDocumentId] = useState("")
    // Or the receipt of a package applied in Settings: the server takes the
    // document and the package digest from it.
    const [appliedTaskId, setAppliedTaskId] = useState("")
    const [preview, setPreview] = useState<SchedulePreview | null>(null)
    const [previewed, setPreviewed] = useState<PackageScheduleRequest | null>(null)
    const [busy, setBusy] = useState(false)
    const [error, setError] = useState("")
    const fileInput = useRef<HTMLInputElement>(null)
    const nameValid = name.trim().length > 0 && Array.from(name.trim()).length <= MAX_TITLE
    const chosen = Boolean(documentId || appliedTaskId)
    const request: PackageScheduleRequest = {
        document_id: documentId || null,
        applied_task_id: appliedTaskId || null,
        name: name.trim(),
        timezone,
    }
    const current = previewed !== null && sameRequest(previewed, request)
    const ready = current && Boolean(preview?.valid)
    const counts = preview?.counts
    const changes = counts ? counts.create + counts.update + counts.delete : 0

    // The package applied in Settings, by reference: encrypted packages are
    // unlocked there, so no password, second upload or cleartext export is
    // needed here. The server re-verifies the package on preview and import.
    const chooseApplied = async () => {
        setPreview(null)
        setPreviewed(null)
        setDocumentId("")
        setAppliedTaskId("")
        setError("")
        setFileName("")
        if (!host.appliedPackage) return
        setBusy(true)
        try {
            const applied = await host.appliedPackage()
            if (!applied) {
                setError(t("projects.package.noneApplied"))
                return
            }
            setFileName(
                t("projects.package.applied", {
                    date: formatDate(applied.applied_at, moment.tz.guess()),
                    sha: applied.sha256.slice(0, 12),
                })
            )
            setAppliedTaskId(applied.task_id)
        } catch (cause) {
            setError(errorMessage(cause))
        } finally {
            setBusy(false)
        }
    }

    const choose = async (file?: File) => {
        setPreview(null)
        setPreviewed(null)
        setDocumentId("")
        setAppliedTaskId("")
        setError("")
        setFileName(file?.name ?? "")
        if (!file || !host.uploadDocument) return
        if (file.name.toLowerCase().endsWith(".ezip")) {
            setError(t("projects.package.encrypted"))
            return
        }
        setBusy(true)
        try {
            setDocumentId(await host.uploadDocument(file))
        } catch (cause) {
            setError(errorMessage(cause))
        } finally {
            setBusy(false)
        }
    }

    const run = async (mode: PackageScheduleMode) => {
        if (!host.packageSchedule || !chosen || !nameValid) return
        setBusy(true)
        setError("")
        try {
            if (mode === PackageScheduleMode.Preview) {
                setPreview(await host.packageSchedule<SchedulePreview>(mode, request))
                setPreviewed(request)
                setBusy(false)
            } else {
                const result = await host.packageSchedule<ScheduleImportResult>(mode, request)
                onImported(result.project.id)
            }
        } catch (cause) {
            setError(errorMessage(cause))
            setBusy(false)
        }
    }

    return (
        <Dialog
            open
            onClose={() => !busy && onClose()}
            maxWidth="md"
            fullWidth
            aria-labelledby={titleId}
        >
            <DialogTitle id={titleId}>{t("projects.package.title")}</DialogTitle>
            {/* A long preview scrolls, and while the import runs nothing in it
                can take focus: the content itself must, to scroll by keyboard. */}
            <DialogContent tabIndex={0} role="region" aria-labelledby={titleId}>
                <Stack
                    spacing={2.5}
                    sx={{
                        mt: 1,
                        // The fields are disabled while a request runs; their
                        // help is still read, so it keeps the readable colour.
                        "& .MuiFormHelperText-root.Mui-disabled": {color: "text.secondary"},
                    }}
                >
                    <Alert severity="info">{t("projects.package.help")}</Alert>
                    {error && <Alert severity="error">{error}</Alert>}
                    <TextField
                        label={t("projects.create.name")}
                        helperText={t("projects.package.nameHelp")}
                        value={name}
                        onChange={(event) => setName(event.target.value)}
                        disabled={busy}
                        inputProps={{maxLength: MAX_TITLE}}
                        required
                        autoFocus
                    />
                    <Autocomplete
                        options={zones}
                        value={timezone}
                        onChange={(_, value) => setTimezone(value)}
                        disabled={busy}
                        renderInput={(params) => (
                            <TextField
                                {...params}
                                label={t("projects.create.timezone")}
                                helperText={t("projects.package.timezoneHelp")}
                            />
                        )}
                    />
                    <Stack direction="row" spacing={2} alignItems="center">
                        {canUpload && (
                            <Button
                                variant="outlined"
                                disabled={busy}
                                onClick={() => fileInput.current?.click()}
                            >
                                {t("projects.package.choose")}
                            </Button>
                        )}
                        {host.appliedPackage && (
                            <Button variant="outlined" disabled={busy} onClick={chooseApplied}>
                                {t("projects.package.useApplied")}
                            </Button>
                        )}
                        {canUpload && (
                            <input
                                ref={fileInput}
                                type="file"
                                accept=".zip,application/zip"
                                hidden
                                aria-label={t("projects.package.choose")}
                                onChange={(event) => {
                                    const file = event.target.files?.[0]
                                    // Cleared so choosing the same file again (to retry
                                    // a failed upload) is a change.
                                    event.target.value = ""
                                    void choose(file)
                                }}
                            />
                        )}
                        <Typography variant="body2" color="text.secondary" noWrap>
                            {fileName || t("projects.import.noFile")}
                        </Typography>
                    </Stack>
                    {preview && !current && (
                        <Alert severity="warning">{t("projects.package.stale")}</Alert>
                    )}
                    {preview && counts && (
                        <>
                            {preview.valid ? (
                                <Alert severity="success" role="status">
                                    <Typography variant="body2">
                                        {preview.project_exists
                                            ? t("projects.package.update", {
                                                  name: preview.name,
                                                  from: preview.previous_source?.revision,
                                                  revision: preview.source.revision,
                                              })
                                            : t("projects.package.create", {
                                                  name: preview.name,
                                                  revision: preview.source.revision,
                                              })}
                                    </Typography>
                                    <Typography variant="body2">
                                        {changes === 0
                                            ? t("projects.package.noChanges")
                                            : t("projects.package.counts", {...counts})}
                                    </Typography>
                                    {counts.kept > 0 && (
                                        <Typography variant="body2">
                                            {t("projects.package.kept", {count: counts.kept})}
                                        </Typography>
                                    )}
                                    <Typography variant="caption" color="text.secondary">
                                        {t("projects.package.source", {
                                            key: preview.source.key,
                                            sha: preview.source.sha256.slice(0, 12),
                                        })}
                                    </Typography>
                                </Alert>
                            ) : (
                                <Alert severity="error" role="status">
                                    <Typography variant="body2">
                                        {t("projects.package.invalid")}
                                    </Typography>
                                    <Box component="ul" sx={{m: 0, pl: 2}}>
                                        {preview.errors.map((problem, index) => (
                                            <li key={`${problem.line}-${index}`}>
                                                {problem.line > 0
                                                    ? t("projects.package.line", {
                                                          line: problem.line,
                                                          message: problem.message,
                                                      })
                                                    : problem.message}
                                            </li>
                                        ))}
                                    </Box>
                                </Alert>
                            )}
                            {preview.tasks.length > 0 && (
                                <Box sx={{overflowX: "auto"}}>
                                    <Table size="small" aria-label={t("projects.package.table")}>
                                        <TableHead>
                                            <TableRow>
                                                <TableCell>{t("projects.editor.title")}</TableCell>
                                                <TableCell>{t("projects.package.when")}</TableCell>
                                                <TableCell>
                                                    {t("projects.package.change")}
                                                </TableCell>
                                            </TableRow>
                                        </TableHead>
                                        <TableBody>
                                            {preview.tasks.map((row) => (
                                                <TableRow key={row.id}>
                                                    <TableCell>{row.task.title}</TableCell>
                                                    <TableCell>
                                                        {formatDate(
                                                            row.task.start,
                                                            preview.timezone ?? "UTC"
                                                        )}
                                                        {row.task.end &&
                                                            ` – ${formatDate(
                                                                row.task.end,
                                                                preview.timezone ?? "UTC"
                                                            )}`}
                                                    </TableCell>
                                                    <TableCell>
                                                        {t(
                                                            `projects.package.changes.${row.change}`
                                                        )}
                                                    </TableCell>
                                                </TableRow>
                                            ))}
                                        </TableBody>
                                    </Table>
                                </Box>
                            )}
                        </>
                    )}
                </Stack>
            </DialogContent>
            <DialogActions>
                <Button disabled={busy} onClick={onClose}>
                    {t("projects.cancel")}
                </Button>
                <Button
                    disabled={busy || !chosen || !nameValid || current}
                    onClick={() => void run(PackageScheduleMode.Preview)}
                >
                    {t("projects.package.preview")}
                </Button>
                <Button
                    variant="contained"
                    disabled={busy || !ready}
                    onClick={() => void run(PackageScheduleMode.Import)}
                >
                    {t("projects.package.commit")}
                </Button>
            </DialogActions>
        </Dialog>
    )
}
