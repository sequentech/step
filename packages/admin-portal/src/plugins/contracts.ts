// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import type {ComponentType, LazyExoticComponent} from "react"

export enum PluginState {
    Enabled = "enabled",
    Disabled = "disabled",
}
export enum Compatibility {
    Compatible = "compatible",
    Incompatible = "incompatible",
}
/** Stable gateway error codes, independent of the message language. */
export enum PluginErrorCode {
    Forbidden = "plugin-forbidden",
    Disabled = "plugin-disabled",
    Incompatible = "plugin-incompatible",
    NotFound = "plugin-not-found",
    Conflict = "plugin-conflict",
    StateConflict = "plugin-state-conflict",
    InvalidInput = "plugin-invalid-input",
    Unavailable = "plugin-unavailable",
}

export interface PluginManifest {
    id: string
    version: string
    api_major: number
    label_key: string
    route: string
    read_permission: string
    permissions: string[]
}
export interface TenantPlugin {
    manifest: PluginManifest
    state: PluginState
    version: number
    compatibility: Compatibility
}
export enum PackageScheduleMode {
    Preview = "preview",
    Import = "import",
}
/**
 * Names the package to plan, never its schedule or source: an uploaded
 * configuration package, or a package applied in Settings by the receipt of
 * its application (the server takes the document and digest from it).
 */
export interface PackageScheduleRequest {
    document_id: string | null
    applied_task_id: string | null
    name: string
    timezone: string | null
}
/**
 * The configuration package the tenant applied last in Settings: the document
 * the server read it from, as the application's task row keeps it. Encrypted
 * packages reach it only through Settings' secure upload; the server
 * re-verifies its bytes whenever a plan reads it.
 */
export interface AppliedPackage {
    /** The application's task: the receipt the plan names. */
    task_id: string
    sha256: string
    applied_at: string
}
/** A package application's task row, as Settings lists them. */
export interface AppliedPackageRow {
    id: string
    created_at: string
    execution_status: string | null
    annotations: unknown
}

/**
 * The newest application that applied its package and names the document it
 * read. Previews, refusals and runs from before the document was recorded are
 * skipped; the rows come newest first.
 */
export const latestApplied = (rows: AppliedPackageRow[]): AppliedPackage | null => {
    for (const row of rows) {
        const annotations = (row.annotations ?? {}) as Record<string, unknown>
        const application = (annotations.application ?? {}) as Record<string, unknown>
        const documentId = annotations.documentId
        const sha256 = annotations.packageSha256
        if (
            row.execution_status === "SUCCESS" &&
            application.outcome === "applied" &&
            typeof documentId === "string" &&
            typeof sha256 === "string"
        ) {
            return {task_id: row.id, sha256, applied_at: row.created_at}
        }
    }
    return null
}

/** What the host gives a plugin's screen: its own operations and the user's permissions. */
export interface PluginHost {
    execute: <T>(operation: string, data: Record<string, unknown>) => Promise<T>
    can: (permission: string) => boolean
    /** Uploads a private document for the tenant and returns its id. */
    uploadDocument?: (file: File) => Promise<string>
    /**
     * Previews or imports the schedule of an uploaded configuration package. The
     * server verifies the signed package and takes the schedule from it.
     */
    packageSchedule?: <T>(mode: PackageScheduleMode, request: PackageScheduleRequest) => Promise<T>
    /** The package applied last in Settings, or null if none was. */
    appliedPackage?: () => Promise<AppliedPackage | null>
}
export interface PluginContribution {
    id: string
    apiMajor: number
    labelKey: string
    route: string
    component: LazyExoticComponent<ComponentType<{host: PluginHost}>>
}
export class PluginRequestError extends Error {
    constructor(
        message: string,
        public code: PluginErrorCode,
        public current?: unknown
    ) {
        super(message)
        Object.setPrototypeOf(this, PluginRequestError.prototype)
    }
}
export const errorMessage = (error: unknown): string =>
    error instanceof Error ? error.message : String(error)
