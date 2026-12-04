// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// Canonical grouped hexadecimal UUID (8-4-4-4-12), case-insensitive.
const UUID_PATTERN = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i

export const isCanonicalUuid = (value: unknown): value is string =>
    typeof value === "string" && value.length === 36 && UUID_PATTERN.test(value)

export interface PreviewPublicationIds {
    tenantId?: string
    documentId?: string
    areaId?: string
    publicationId?: string
}

/**
 * Builds the public bucket URL for a publication preview, or returns null when
 * any of the route identifiers is missing or not a canonical UUID. Valid IDs
 * are used verbatim (casing preserved).
 */
export const buildPreviewPublicationUrl = (
    publicBucketUrl: string,
    {tenantId, documentId, areaId, publicationId}: PreviewPublicationIds
): string | null => {
    if (
        !isCanonicalUuid(tenantId) ||
        !isCanonicalUuid(documentId) ||
        !isCanonicalUuid(areaId) ||
        !isCanonicalUuid(publicationId)
    ) {
        return null
    }
    return `${publicBucketUrl}tenant-${tenantId}/document-${documentId}/${publicationId}.json`
}
