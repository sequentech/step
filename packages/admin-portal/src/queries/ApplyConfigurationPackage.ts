// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {gql} from "@apollo/client"

/** Preview or apply a complete configuration package (hasura action
 * apply_configuration_package, harvest POST /apply-configuration-package).
 * $importSections is what to import; null imports every section carried.
 * An Apply with an import selection names its Preview in $previewTaskId. */
export const APPLY_CONFIGURATION_PACKAGE = gql`
    mutation ApplyConfigurationPackage(
        $tenantId: String!
        $documentId: String!
        $mode: String!
        $requirements: jsonb
        $encryptedPayloadSha256: String
        $projects: String
        $projectsTimezone: String
        $importSections: [String!]
        $previewTaskId: uuid
    ) {
        apply_configuration_package(
            tenant_id: $tenantId
            document_id: $documentId
            mode: $mode
            requirements: $requirements
            encrypted_payload_sha256: $encryptedPayloadSha256
            projects: $projects
            projects_timezone: $projectsTimezone
            import_sections: $importSections
            preview_task_id: $previewTaskId
        ) {
            task_execution {
                id
                execution_status
                annotations
            }
        }
    }
`

/** Apply with the exact successful Preview task: required by a managed
 * roster, portable messaging or an explicit import selection. Ordinary
 * legacy deliveries keep the original operation, which names the Preview
 * only when importing Projects. */
export const APPLY_MANAGED_CONFIGURATION_PACKAGE = gql`
    mutation ApplyManagedConfigurationPackage(
        $tenantId: String!
        $documentId: String!
        $requirements: jsonb
        $encryptedPayloadSha256: String
        $previewTaskId: uuid!
        $keepMessagingProviders: [String!]
        $projects: String
        $projectsTimezone: String
        $importSections: [String!]
    ) {
        apply_configuration_package(
            tenant_id: $tenantId
            document_id: $documentId
            mode: "apply"
            requirements: $requirements
            encrypted_payload_sha256: $encryptedPayloadSha256
            preview_task_id: $previewTaskId
            keep_messaging_providers: $keepMessagingProviders
            projects: $projects
            projects_timezone: $projectsTimezone
            import_sections: $importSections
        ) {
            task_execution {
                id
                execution_status
                annotations
            }
        }
    }
`

/** The tenant's earlier package applications, newest first. */
export const LIST_PACKAGE_APPLICATIONS = gql`
    query ListPackageApplications($tenantId: uuid!) {
        sequent_backend_tasks_execution(
            where: {tenant_id: {_eq: $tenantId}, type: {_eq: "APPLY_CONFIGURATION_PACKAGE"}}
            order_by: {created_at: desc}
            limit: 10
        ) {
            id
            created_at
            execution_status
            executed_by_user
            annotations
        }
    }
`

/** One package application's task row, looked up within the tenant only. Its
 * logs carry the reason when the task stopped before saving a record. */
export const GET_PACKAGE_TASK = gql`
    query GetPackageTask($taskId: uuid!, $tenantId: uuid!) {
        sequent_backend_tasks_execution(where: {id: {_eq: $taskId}, tenant_id: {_eq: $tenantId}}) {
            id
            execution_status
            annotations
            logs
        }
    }
`
