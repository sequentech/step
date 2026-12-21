// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {gql} from "@apollo/client"
export const TENANT_PLUGINS = gql`
    query TenantPlugins {
        tenant_plugins {
            data
        }
    }
`
export const SET_PLUGIN_STATE = gql`
    mutation SetTenantPluginState($plugin_id: String!, $state: String!, $expected_version: Int!) {
        set_tenant_plugin_state(
            plugin_id: $plugin_id
            state: $state
            expected_version: $expected_version
        ) {
            data
        }
    }
`
export const EXECUTE_PLUGIN = gql`
    mutation ExecutePluginOperation($plugin_id: String!, $operation: String!, $data: jsonb!) {
        execute_plugin_operation(plugin_id: $plugin_id, operation: $operation, data: $data) {
            data
        }
    }
`
// The schedule, revision and digest come from the package's verified bytes on
// the server; a request names the uploaded package and nothing it contains.
export const PREVIEW_PROJECT_SCHEDULE_IMPORT = gql`
    mutation PreviewProjectScheduleImport(
        $document_id: String
        $applied_task_id: String
        $name: String!
        $timezone: String
    ) {
        preview_project_schedule_import(
            document_id: $document_id
            applied_task_id: $applied_task_id
            name: $name
            timezone: $timezone
        ) {
            data
        }
    }
`
export const IMPORT_PROJECT_SCHEDULE = gql`
    mutation ImportProjectSchedule(
        $document_id: String
        $applied_task_id: String
        $name: String!
        $timezone: String
    ) {
        import_project_schedule(
            document_id: $document_id
            applied_task_id: $applied_task_id
            name: $name
            timezone: $timezone
        ) {
            data
        }
    }
`

/**
 * The tenant's newest successful package application that applied its package
 * and kept the document it read. The server filters and orders the rows, so
 * any number of newer failed runs or previews never hide it.
 */
export const LATEST_APPLIED_PACKAGE = gql`
    query LatestAppliedPackage($tenantId: uuid!) {
        sequent_backend_tasks_execution(
            where: {
                tenant_id: {_eq: $tenantId}
                type: {_eq: "APPLY_CONFIGURATION_PACKAGE"}
                execution_status: {_eq: "SUCCESS"}
                annotations: {
                    _contains: {application: {outcome: "applied"}}
                    _has_key: "documentId"
                }
            }
            order_by: {created_at: desc}
            limit: 1
        ) {
            id
            created_at
            execution_status
            annotations
        }
    }
`
