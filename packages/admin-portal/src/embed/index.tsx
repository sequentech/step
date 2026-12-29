// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import "../index.css"
import "../../public/roboto.css"
import "../services/i18n"
import "./readOnly.css"
import React, {StrictMode, useEffect, useState} from "react"
import {createRoot} from "react-dom/client"
import {Alert, AlertTitle, Box, Typography} from "@mui/material"
import {initCore} from "@sequentech/ui-core"
import introspection from "virtual:admin-preview-schema"
import sqlWasmUrl from "sql.js/dist/sql-wasm.wasm?url"
import type {Database} from "sql.js"
import {
    AdminPreviewError,
    EAdminPreviewKind,
    adminPreviewMessage,
    readAdminPreviewMessage,
    replyTarget,
    type AdminPreviewReply,
    type AdminPreviewRequest,
} from "./protocol"
import {tablesOf, type Tables} from "./tables"
import {AdminEmbed} from "./AdminEmbed"
import {adminSchema} from "./localApollo"
import {tallyDatabase} from "./tallyDatabase"
import {installReadOnly} from "./readOnly"

/**
 * `embed.html`: the admin portal's screens for a document the framing window sends, the
 * Election Test Explorer's view of a test's event or tally (see `protocol.ts`).
 */
interface Shown {
    request: AdminPreviewRequest
    tables: Tables
    database?: Database
    sequence: number
}

const host = window.parent
let replyTo = "*"
const reply = (message: AdminPreviewReply) =>
    host.postMessage(adminPreviewMessage(message), replyTo)

const issuesOf = (error: unknown) =>
    error instanceof AdminPreviewError
        ? error.issues
        : [error instanceof Error ? error.message : String(error)]

/** Says `rendered` once the screens have settled: the event's tabs or the tally's steps. */
function useRenderedReport(shown: Shown | undefined) {
    useEffect(() => {
        if (!shown) return
        const kind = shown.request.kind
        const started = Date.now()
        const ready = () =>
            kind === EAdminPreviewKind.TALLY
                ? document.querySelector("[data-tally-id]")
                : document.querySelector(".MuiTabs-root [role=tab]")
        const timer = window.setInterval(() => {
            const error = document.querySelector(".admin-preview-error")
            if (ready() && !error) {
                window.clearInterval(timer)
                reply({type: "rendered", detail: `${kind} ${location.hash || ""}`.trim()})
            } else if (Date.now() - started > 20_000) {
                window.clearInterval(timer)
                reply({type: "error", detail: `The ${kind} screens did not finish rendering`})
            }
        }, 200)
        return () => window.clearInterval(timer)
    }, [shown])
}

class Boundary extends React.Component<
    React.PropsWithChildren<{onError: (error: unknown) => void}>,
    {error?: string}
> {
    state: {error?: string} = {}
    static getDerivedStateFromError(error: unknown) {
        return {error: error instanceof Error ? error.message : String(error)}
    }
    componentDidCatch(error: unknown) {
        this.props.onError(error)
    }
    render() {
        return this.state.error ? <Problem issues={[this.state.error]} /> : this.props.children
    }
}

const Problem: React.FC<{issues: string[]}> = ({issues}) => (
    <Alert severity="error" className="admin-preview-error" sx={{m: 2}}>
        <AlertTitle>The admin portal could not show this document</AlertTitle>
        <Box component="ul" sx={{m: 0, pl: 2}}>
            {issues.map((issue) => (
                <li key={issue}>{issue}</li>
            ))}
        </Box>
    </Alert>
)

const Embed: React.FC = () => {
    const [shown, setShown] = useState<Shown>()
    const [issues, setIssues] = useState<string[]>()
    useRenderedReport(issues ? undefined : shown)

    useEffect(() => {
        let sequence = 0
        const onMessage = async (event: MessageEvent) => {
            if (event.source !== host) return
            let request: AdminPreviewRequest | undefined
            try {
                request = readAdminPreviewMessage(event.data)
                if (!request) return
                replyTo = replyTarget(event.origin)
                const tables = tablesOf(request)
                const database =
                    request.kind === EAdminPreviewKind.TALLY
                        ? await tallyDatabase(tables, adminSchema(introspection), sqlWasmUrl)
                        : undefined
                sequence += 1
                setIssues(undefined)
                setShown({request, tables, database, sequence})
            } catch (error) {
                replyTo = replyTarget(event.origin)
                const reasons = issuesOf(error)
                setIssues(reasons)
                reply({type: "error", detail: reasons.join("; ")})
            }
        }
        window.addEventListener("message", onMessage)
        reply({type: "ready"})
        return () => window.removeEventListener("message", onMessage)
    }, [])

    if (issues) return <Problem issues={issues} />
    if (!shown)
        return (
            <Typography role="status" sx={{m: 2}} color="text.secondary">
                Waiting for an election event or tally to show
            </Typography>
        )
    return (
        <Boundary
            key={shown.sequence}
            onError={(error) => reply({type: "error", detail: issuesOf(error).join("; ")})}
        >
            <AdminEmbed
                key={shown.sequence}
                request={shown.request}
                tables={shown.tables}
                introspection={introspection}
                database={shown.database}
            />
        </Boundary>
    )
}

installReadOnly()
initCore().catch((error: unknown) => console.error("sequent-core did not load", error))

createRoot(document.getElementById("root") as HTMLElement).render(
    <StrictMode>
        <Embed />
    </StrictMode>
)
