// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {expect} from "@playwright/test"
import {test as base} from "@sequentech/ui-test-kit/coverage/fixture"
import {readFileSync} from "node:fs"
import {extendSchema, parse} from "graphql"
import {resolve, dirname} from "node:path"
import {fileURLToPath} from "node:url"
import {serveDist} from "@sequentech/ui-test-kit/server/static"
import {routePortal, type PortalServices} from "@sequentech/ui-test-kit/adapters/playwright"
import {GraphQLMock, loadClientSchema} from "@sequentech/ui-test-kit/mocks/graphql"
import {OidcMock, type OidcUser} from "@sequentech/ui-test-kit/mocks/oidc"
import {S3Mock} from "@sequentech/ui-test-kit/mocks/s3"
import {ViolationLog} from "@sequentech/ui-test-kit/mocks/violations"
import {FIXED_TIME, IDS} from "@sequentech/ui-test-kit/fixtures"

import {withConfigurationPackageActions} from "./settings/configurationPackageSchema"

const directory = resolve(dirname(fileURLToPath(import.meta.url)), "../..")
const DIRECT_HSM_ORIGIN = "http://localhost:3002"
export const TENANT_ID = IDS.tenant
export const SECOND_TENANT_ID = "10000000-0000-4000-8000-000000000002"
export interface AdminPortal extends PortalServices {
    now: number
    trustee?: string
    /** Whom the identity provider signs in; changing it before a sign-in hands the laptop over. */
    user: Omit<OidcUser, "attributes">
}
export const test = base.extend<
    {
        portal: AdminPortal
        roles: string[]
        trustee: string | undefined
        acr: string | undefined
        configurationPackageActions: boolean
        directHsm: boolean
    },
    {dist: Awaited<ReturnType<typeof serveDist>>}
>({
    roles: [
        [
            "admin-user",
            "election-event-read",
            "election-event-write",
            "election-event-create",
            "election-read",
        ],
        {option: true},
    ],
    /** The `trustee` claim Keycloak adds for a user with the trustee attribute. */
    trustee: [undefined, {option: true}],
    /** The authentication level of a plain sign-in; "gold" spares a journey the step-up. */
    acr: [undefined, {option: true}],
    configurationPackageActions: [false, {option: true}],
    directHsm: [false, {option: true}],
    dist: [
        // Playwright requires an object pattern for a fixture without dependencies.
        // eslint-disable-next-line no-empty-pattern
        async ({}, use, workerInfo) => {
            const dist = await serveDist(
                resolve(directory, "dist"),
                undefined,
                workerInfo,
                DIRECT_HSM_ORIGIN
            )
            try {
                await use(dist)
            } finally {
                await dist.close()
            }
        },
        {scope: "worker"},
    ],
    // Keep the real registered origin, but never connect to whatever happens to
    // occupy port 3002. A per-context proxy serves only this worker's fixture,
    // including OIDC callbacks Chromium does not pass back through its route.
    proxy: async ({dist, directHsm}, use) => {
        await use(directHsm ? {server: dist.origin, bypass: "<-loopback>"} : undefined)
    },
    portal: async (
        {context, page, dist, roles, trustee, acr, configurationPackageActions, directHsm},
        use
    ) => {
        const origin = directHsm ? DIRECT_HSM_ORIGIN : dist.origin
        const violations = new ViolationLog()
        const s3 = new S3Mock({origin, violations})
        const baseline = loadClientSchema(resolve(directory, "graphql.schema.json"))
        const schema = withConfigurationPackageActions(
            baseline,
            resolve(directory, "../../hasura/metadata/actions.graphql"),
            configurationPackageActions
        )
        const graphql = new GraphQLMock({
            schema: directHsm
                ? extendSchema(
                      schema,
                      parse(
                          readFileSync(
                              resolve(directory, "../../hasura/felix3-direct-hsm/actions.graphql"),
                              "utf8"
                          ).replace(
                              "type Mutation {",
                              `extend type ${schema.getMutationType()?.name} {`
                          )
                      )
                  )
                : schema,
            violations,
        })
        const oidc = new OidcMock({
            origin,
            violations,
            defaultAcr: acr,
            now: () => portal.now,
            realms: [TENANT_ID, SECOND_TENANT_ID].map((tenantId) => ({
                name: `tenant-${tenantId}`,
                clients: ["admin-portal"],
                get user() {
                    return {...portal.user, attributes: {"tenant-id": [tenantId]}}
                },
                claims: ({user}) => ({
                    "trustee": portal.trustee ?? "",
                    "https://hasura.io/jwt/claims": {
                        "x-hasura-default-role": "admin-user",
                        "x-hasura-allowed-roles": roles,
                        "x-hasura-tenant-id": tenantId,
                        "x-hasura-user-id": user.id,
                    },
                    ...(trustee === undefined ? {} : {trustee}),
                }),
            })),
        })
        const portal: AdminPortal = {
            now: Date.parse(FIXED_TIME),
            user: {id: IDS.voter, username: "synthetic-admin"},
            origin,
            violations,
            s3,
            graphql,
            oidc,
            settings: {
                QUERY_POLL_INTERVAL_MS: 3_600_000,
                QUERY_FAST_POLL_INTERVAL_MS: 3_600_000,
                DEFAULT_TENANT_ID: TENANT_ID,
                ONLINE_VOTING_CLIENT_ID: "admin-portal",
                KEYCLOAK_URL: oidc.serverUrl(),
                HASURA_URL: `${origin}/v1/graphql`,
                PUBLIC_BUCKET_URL: s3.publicBucketUrl(),
                APP_VERSION: "test",
                APP_HASH: "test",
                VOTING_PORTAL_URL: `${origin}/voting`,
                RESULTS_PORTAL_URL: `${origin}/results`,
            },
        }
        graphql.on("IntrospectionQuery", () => ({data: {}}))
        graphql.on("ListTrusteeBoards", () => ({data: {list_trustee_boards: {boards: []}}}))
        // Synthetic events are unpublished unless a journey supplies a signed snapshot.
        graphql.on("GetLifecycleSnapshots", () => ({
            data: {get_lifecycle_snapshots: {snapshots: []}},
        }))
        graphql.on("GetScheduledOutcomes", () => ({
            data: {get_scheduled_outcomes: {outcomes: [], retained_closes: []}},
        }))
        graphql.on("PreviewScheduledOutcomeChange", () => ({
            data: {
                preview_scheduled_outcome_change: {
                    applies: null,
                    applies_message_key: null,
                    changes: [],
                },
            },
        }))
        graphql.on("sequent_backend_scheduled_event", () => ({
            data: {
                sequent_backend_scheduled_event: [],
                sequent_backend_scheduled_event_aggregate: {aggregate: {count: 0}},
            },
        }))
        // Default empty signing reads; signing journeys replace these with their own state.
        graphql.on("SigningWaitingRequests", () => ({
            data: {signingWaitingRequests: {requests: []}},
        }))
        graphql.on("SigningEventInfo", () => ({
            data: {signingEventInfo: {time_zone: null, titles: {}}},
        }))
        graphql.on("GetHeldReportRequests", () => ({
            data: {signingHeldReportRequests: {requests: []}},
        }))
        const tenant = {
            id: TENANT_ID,
            slug: "synthetic",
            annotations: {},
            settings: {
                language_conf: {enabled_language_codes: ["en"], default_language_code: "en"},
            },
            is_active: true,
            labels: {},
            voting_channels: ["ONLINE"],
            created_at: FIXED_TIME,
            updated_at: FIXED_TIME,
            test: true,
        }
        const secondTenant = {...tenant, id: SECOND_TENANT_ID, slug: "second"}
        graphql.on("GetTenantBySlug", ({variables}) => ({
            data: {
                sequent_backend_tenant: [tenant, secondTenant].filter(
                    (row) => row.slug === variables.slug
                ),
            },
        }))
        graphql.on("GetTenantById", () => ({data: {sequent_backend_tenant: [tenant]}}))
        graphql.on("sequent_backend_tenant", ({headers}) => {
            const token = headers.authorization?.replace(/^Bearer /, "")
            const claims = token ? oidc.verifyAccessToken(token) : undefined
            const scope = (
                claims?.["https://hasura.io/jwt/claims"] as Record<string, unknown> | undefined
            )?.["x-hasura-tenant-id"]
            const rows = [tenant, secondTenant].filter((row) => row.id === scope)
            return {
                data: {
                    sequent_backend_tenant: rows,
                    sequent_backend_tenant_aggregate: {aggregate: {count: rows.length}},
                },
            }
        })
        // The portal loads the tenant's plugins for its menu; this tenant never turned any on.
        graphql.on("TenantPlugins", () => ({
            data: {
                tenant_plugins: {
                    data: {
                        plugins: [
                            {
                                manifest: {
                                    id: "projects",
                                    version: "1.0.0",
                                    api_major: 1,
                                    label_key: "projects.title",
                                    route: "/plugins/projects",
                                    read_permission: "projects-read",
                                    permissions: [
                                        "projects-read",
                                        "projects-write",
                                        "projects-manage",
                                    ],
                                },
                                state: "disabled",
                                version: 0,
                                compatibility: "compatible",
                            },
                        ],
                    },
                },
            },
        }))
        graphql.on("election_events_tree", () => ({data: {sequent_backend_election_event: []}}))
        // Server-held signing keys (#4450) are not configured unless a journey says so:
        // members sign with their certificates.
        graphql.on("SigningServerHeldSigning", () => ({
            data: {signingServerHeldSigning: {availability: "not-configured"}},
        }))
        graphql.on("sequent_backend_election_event", () => ({
            data: {
                sequent_backend_election_event: [],
                sequent_backend_election_event_aggregate: {aggregate: {count: 0}},
            },
        }))
        // Ballot box seals (#4445): events seal at close unless their presentation
        // says otherwise, so dashboards, menus and tallies read the seals. By
        // default no box is sealed and none failed; a journey that needs seals
        // answers them itself (publishedBallotBoxes).
        graphql.on("GetBallotBoxSeals", () => ({data: {sequent_backend_ballot_box_seal: []}}))
        graphql.on("GetEventBallotBoxSeals", () => ({data: {sequent_backend_ballot_box_seal: []}}))
        graphql.on("GetFailedBallotBoxSeals", () => ({data: {sequent_backend_ballot_box_seal: []}}))
        graphql.on("GetBallotBoxAreas", () => ({data: {sequent_backend_ballot_style: []}}))
        // Validate at request time so advancing the clock does not retroactively expire prior reads.
        const handleGraphQL = graphql.handle.bind(graphql)
        graphql.handle = async (request) => {
            const token = request.headers.authorization?.replace(/^Bearer /, "")
            if (token && !oidc.verifyAccessToken(token))
                violations.add("GraphQL used an invalid or expired bearer token")
            return handleGraphQL(request)
        }
        const errors: string[] = []
        page.on("pageerror", (error) => errors.push(error.message))
        await page.clock.install({time: Date.parse(FIXED_TIME)})
        const unroute = await routePortal(context, portal)
        // React-admin's known telemetry image is answered locally; it never leaves the browser.
        await context.route(
            `https://react-admin-telemetry.marmelab.com/react-admin-telemetry?domain=${new URL(origin).hostname}`,
            (route) => {
                const request = route.request()
                if (request.method() !== "GET" || request.resourceType() !== "image") {
                    violations.add(
                        `Unexpected telemetry request: ${request.method()} ${request.resourceType()}`
                    )
                    return route.abort("blockedbyclient")
                }
                return route.fulfill({status: 204, body: ""})
            }
        )
        try {
            await use(portal)
        } finally {
            await unroute()
            if (violations.list().length || errors.length) test.info().expectedStatus = "passed"
            expect(violations.list(), "unexpected service requests").toEqual([])
            expect(errors, "unhandled page exceptions").toEqual([])
            for (const call of graphql.calls.filter(
                (call) => !["GetTenantById", "GetTenantBySlug"].includes(call.operationName)
            )) {
                const token = call.headers.authorization?.replace(/^Bearer /, "")
                expect(
                    token &&
                        oidc.tokenRequests.some((record) => record.issued?.access_token === token),
                    `${call.operationName} must use an issued bearer token`
                ).toBeTruthy()
            }
        }
    },
})
/** A ballot box of an election, by its area. */
export interface BallotBox {
    electionId: string
    areaId: string
    areaName: string
}

/**
 * Every given ballot box is sealed and its seal published on the bulletin
 * board, as after a Seal at close event's close: tallies may start (#4445).
 */
export function publishedBallotBoxes(portal: AdminPortal, eventId: string, boxes: BallotBox[]) {
    const at = new Date(portal.now).toISOString()
    portal.graphql.on("GetBallotBoxSeals", ({variables}) => {
        const electionIds = (variables.electionIds as string[] | undefined) ?? []
        return {
            data: {
                sequent_backend_ballot_box_seal: boxes
                    .filter(
                        (box) =>
                            variables.electionEventId === eventId &&
                            electionIds.includes(box.electionId)
                    )
                    .map((box, index) => ({
                        id: `5ea10000-0000-4000-8000-${String(index + 1).padStart(12, "0")}`,
                        election_id: box.electionId,
                        area_id: box.areaId,
                        area: {id: box.areaId, name: box.areaName},
                        area_name: box.areaName,
                        status: "published",
                        closed_at: at,
                        grace_deadline: at,
                        closed_by: {kind: "scheduled"},
                        sealed_at: at,
                        ballots_in_box: 0,
                        ballots_counted: 0,
                        seal_hash: "0".repeat(128),
                        failure_reason: null,
                        public_document_id: null,
                        public_path: null,
                        published_at: at,
                        last_attempt_at: at,
                        waiting_reason: null,
                    })),
            },
        }
    })
    portal.graphql.on("GetEventBallotBoxSeals", ({variables}) => ({
        data: {
            sequent_backend_ballot_box_seal:
                variables.electionEventId === eventId && boxes.length
                    ? [{id: "5ea10000-0000-4000-8000-000000000001"}]
                    : [],
        },
    }))
}

export {expect}
