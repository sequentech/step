// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {useEffect, useState} from "react"
import {supportReferenceOf} from "./supportReference"

interface IComputedReference {
    applicationId: string
    reference: string
}

/**
 * The support reference of an application, once computed. `null` before
 * that, for no application, and where the browser can't hash (Web Crypto
 * needs a secure origin).
 */
export const useSupportReference = (applicationId?: string | null): string | null => {
    const [computed, setComputed] = useState<IComputedReference | null>(null)

    useEffect(() => {
        if (!applicationId) {
            return
        }
        let current = true
        const compute = async () => {
            try {
                const reference = await supportReferenceOf(applicationId)
                if (current) {
                    setComputed({applicationId, reference})
                }
            } catch {
                if (current) {
                    setComputed(null)
                }
            }
        }
        void compute()
        return () => {
            current = false
        }
    }, [applicationId])

    return computed && computed.applicationId === applicationId ? computed.reference : null
}
