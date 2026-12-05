// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {ApolloLink, gql} from "@apollo/client"
import {execute} from "@apollo/client/link"
import {Observable} from "rxjs"
import {boundedQueryLink, QUERY_RETRY_DELAY_MS, QUERY_TIMEOUT_MS} from "./queryTimeoutLink"

const QUERY = gql`
    query Status {
        status
    }
`
const MUTATION = gql`
    mutation Cast {
        cast
    }
`

afterEach(() => jest.useRealTimers())

// A terminating link that hangs until its fetch signal aborts, like a stalled fetch.
const hangingThenOk = (answerOnAttempt: number) => {
    const signals: AbortSignal[] = []
    const link = new ApolloLink(
        (operation) =>
            new Observable((observer) => {
                const signal = operation.getContext().fetchOptions?.signal as AbortSignal
                signals.push(signal)
                if (signals.length === answerOnAttempt) {
                    observer.next({data: {status: "ok"}})
                    observer.complete()
                    return
                }
                signal?.addEventListener("abort", () => observer.error(signal.reason))
            })
    )
    return {signals, link}
}

const run = (link: ApolloLink, query = QUERY) =>
    new Promise((resolve, reject) =>
        execute(
            ApolloLink.from([boundedQueryLink, link]),
            {query},
            {
                client: {} as never,
            }
        ).subscribe({next: resolve, error: reject})
    )

test("a hung query is aborted after the deadline and retried once with backoff", async () => {
    jest.useFakeTimers()
    const {signals, link} = hangingThenOk(2)
    const result = run(link)
    await jest.advanceTimersByTimeAsync(QUERY_TIMEOUT_MS)
    expect(signals[0].aborted).toBe(true)
    expect(signals).toHaveLength(1)
    await jest.advanceTimersByTimeAsync(QUERY_RETRY_DELAY_MS * 2)
    await expect(result).resolves.toEqual({data: {status: "ok"}})
    expect(signals).toHaveLength(2)
})

test("a query that keeps hanging fails after one retry instead of spinning forever", async () => {
    jest.useFakeTimers()
    const {signals, link} = hangingThenOk(0)
    const result = run(link)
    const settled = expect(result).rejects.toThrow("timed out")
    await jest.advanceTimersByTimeAsync(QUERY_TIMEOUT_MS * 2 + QUERY_RETRY_DELAY_MS * 2)
    await settled
    expect(signals).toHaveLength(2)
})

test("mutations get no deadline and no automatic retry", async () => {
    const {signals, link} = hangingThenOk(1)
    await expect(run(link, MUTATION)).resolves.toEqual({data: {status: "ok"}})
    expect(signals).toEqual([undefined])
})
