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
/** Names an uploaded configuration package; never its schedule or source. */
export interface PackageScheduleRequest {
    document_id: string
    name: string
    timezone: string | null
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
