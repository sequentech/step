// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {ApolloLink} from "@apollo/client"
import {RetryLink} from "@apollo/client/link/retry"
import {OperationTypeNode} from "graphql"
import {Observable} from "rxjs"

/**
 * Hard limit for one GraphQL query attempt. On a LAN without internet an
 * Android phone may route a request over mobile data where it never settles;
 * without a deadline the voter waits on a spinner until they reload.
 */
export const QUERY_TIMEOUT_MS = 15_000
export const QUERY_RETRY_DELAY_MS = 1_000

// Only reads are bounded and retried. Mutations (casting a vote, accepting
// materials) keep their existing behaviour so a slow cast is never resent.
const isQuery = (operation: ApolloLink.Operation) =>
    operation.operationType === OperationTypeNode.QUERY

export const queryTimeoutLink = new ApolloLink((operation, forward) => {
    if (!isQuery(operation)) return forward(operation)
    return new Observable((observer) => {
        const controller = new AbortController()
        const timer = setTimeout(
            () => controller.abort(new Error("GraphQL query timed out")),
            QUERY_TIMEOUT_MS
        )
        operation.setContext(({fetchOptions}: {fetchOptions?: RequestInit}) => ({
            fetchOptions: {...fetchOptions, signal: controller.signal},
        }))
        const subscription = forward(operation).subscribe({
            next: (value) => observer.next(value),
            error: (error) => {
                clearTimeout(timer)
                observer.error(error)
            },
            complete: () => {
                clearTimeout(timer)
                observer.complete()
            },
        })
        return () => {
            clearTimeout(timer)
            subscription.unsubscribe()
        }
    })
})

/** One automatic retry, after a short backoff, for failed or timed-out queries. */
export const queryRetryLink = new RetryLink({
    delay: {initial: QUERY_RETRY_DELAY_MS, max: QUERY_RETRY_DELAY_MS * 2, jitter: false},
    attempts: {max: 2, retryIf: (error, operation) => !!error && isQuery(operation)},
})

/** Retry wraps the timeout so every attempt gets its own deadline. */
export const boundedQueryLink = ApolloLink.from([queryRetryLink, queryTimeoutLink])
