// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {atViewport} from "../../../../test-support/storybook/viewport"
import React from "react"
import initCore from "sequent-core"
import ballotFixture from "../../../../voting-portal/src/components/__stories__/ballotProof.json"
import {IPermissions} from "@/types/keycloak"
import {GraphQLError} from "graphql"
import type {StoryObj} from "@storybook/react-vite"
import {expect, fn, userEvent, waitFor, within} from "storybook/test"
import {AdminStoryProvider, EVENT_ID, graphqlBoundary} from "@/__stories__/AdminStoryProvider"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import {MyTimeZoneProvider} from "@/providers/EventTimeZoneProvider"
import {LogEntryDialog, type ILogRow} from "./LogEntryDialog"
import {ELogScope, type ILogTarget} from "./logScope"
import {triggerOverrideTranslations} from "@/services/i18n"
import {
    ADMIN_KEY,
    DELETED_EVENT_DATABASE,
    DELETED_EVENT_ENTRY,
    DECLARED_SHA256,
    RETIRED_SYSTEM_KEY,
    IMPORTED_EVENT_ENTRY,
    IMPORTED_FILE_SHA256,
    EXPORT_ENTRY,
    KEYCLOAK_CONSOLE_ENTRY,
    LOCKOUT_ENTRY,
    SETTINGS_ENTRY,
    MESSAGING_PROVIDER_ENTRY,
    STATE_HASH,
    SYSTEM_SIGNATURE,
    TENANT_LOG_ZONE,
    UNKNOWN_ACCOUNT_ENTRY,
    WRITER_STARTED_ENTRY,
    tenantLogRows,
} from "./__stories__/tenantLogFixture"

interface Scenario {
    entry: ILogRow | null
    log: ILogTarget
    zone: string
    myZone: string
    onClose: () => void
    readinessTerminology?: "areas" | "districts"
    pendingCast?: boolean
    tamperedCast?: boolean
    proofError?: boolean
    withoutMetadata?: boolean
}

const TENANT_LOG: ILogTarget = {kind: ELogScope.TENANT}
const SEAL_HASH = `ef187f0b${"3c".repeat(56)}22a65e5b`
const SEALED = "Ballot box of the North area sealed: 1,340 of 1,342 ballots counted."

const BALLOT_LOG_ENTRIES = [
    {
        id: "18443",
        kind: "BallotReceived",
        timestamp: 1833186097,
        description: `Ballot ${ballotFixture.proof.ballot_id} received`,
        voter_public_key: "gTl3Dqh9F19Wo1Rmw0x+zMuNipG07jeiXfYPW4/Js5Q=",
    },
    {
        id: "18445",
        kind: "CastVote",
        timestamp: 1833186225,
        description: `Ballot ${ballotFixture.proof.ballot_id} cast, online`,
        voter_public_key: null,
    },
]

/** An entry of an election event's log whose kind has an explanation of its own. */
const SEAL_ENTRY: ILogRow = {
    id: 18442,
    created: 1833186098,
    statement_timestamp: 1833186097,
    statement_kind: "BallotBoxSealed",
    user_id: "",
    message: JSON.stringify({
        sender: {name: "", pk: ADMIN_KEY},
        system_signature: SYSTEM_SIGNATURE,
        user_id: null,
        username: null,
        statement: {
            head: {event_type: "SYSTEM", log_type: "INFO", description: SEALED},
            body: {BallotBoxSealed: [null, "north", SEAL_HASH, 1342, 1340, null]},
        },
    }),
}

const byKind = (kind: string, id: number) => {
    const row = tenantLogRows().find((entry) => entry.statement_kind === kind && entry.id === id)
    if (!row) throw new Error(`The tenant log fixture has no ${kind} entry ${id}`)
    return row
}

let graphql: ReturnType<typeof graphqlBoundary>

const meta = {
    title: "Admin/Logs/LogEntryDialog",
    component: LogEntryDialog,
    args: {
        entry: SETTINGS_ENTRY,
        log: TENANT_LOG,
        zone: TENANT_LOG_ZONE,
        myZone: "America/New_York",
        onClose: fn(),
    },
    beforeEach: async ({args}) => {
        triggerOverrideTranslations(
            args.readinessTerminology === "districts"
                ? {
                      en: {
                          "logsScreen.readiness.fields.areas": "Districts",
                          "logsScreen.readiness.fields.counts_by_area": "Voters by district",
                          "logsScreen.readiness.fields.current_voter_counts":
                              "Current voters by district",
                          "logsScreen.readiness.checks.configuration":
                              "Both events have matching approved content, approvers and districts.",
                          "logsScreen.readiness.checks.certified_voters":
                              "Both events match the certified district registry.",
                      },
                  }
                : undefined
        )
        if (["BallotReceived", "CastVote"].includes(args.entry?.statement_kind ?? ""))
            await initCore()
        graphql = graphqlBoundary(
            {
                BallotBoxEntry: () =>
                    args.proofError
                        ? {errors: [new GraphQLError("Synthetic log unavailable")]}
                        : {
                              data: {
                                  ballot_box_entry: {
                                      payload: {
                                          ...ballotFixture.proof,
                                          ...(args.pendingCast
                                              ? {cast_entry: null, voting_channel: ""}
                                              : {}),
                                          ...(args.tamperedCast ? {cast_entry: "AAAA"} : {}),
                                          ...(args.withoutMetadata
                                              ? {}
                                              : {
                                                    log_entries: args.pendingCast
                                                        ? BALLOT_LOG_ENTRIES.slice(0, 1)
                                                        : BALLOT_LOG_ENTRIES,
                                                }),
                                      },
                                  },
                              },
                          },
                BallotBoxKeys: () => ({data: {ballot_box_keys: {payload: ballotFixture.trusted}}}),
            },
            {schema: true}
        )
        await graphql.ready
        return () => triggerOverrideTranslations()
    },
    render: ({myZone, ...args}: Scenario) => (
        <AdminStoryProvider boundary={graphql}>
            <MyTimeZoneProvider zone={myZone}>
                <LogEntryDialog {...args} />
            </MyTimeZoneProvider>
        </AdminStoryProvider>
    ),
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

const dialog = async () => {
    const element = await within(document.body).findByRole("dialog")
    await waitFor(() => expect(element).toBeVisible())
    return within(element)
}

/** The row of the changes table that names `path`. */
const changeRow = (view: ReturnType<typeof within>, path: string) =>
    within(view.getByText(path).closest("tr") as HTMLElement)

export const MessagingProviderChange: Story = {
    args: {entry: MESSAGING_PROVIDER_ENTRY},
    play: async () => {
        const row = changeRow(await dialog(), "sender.provider_endpoint")
        await expect(row.getByText("Real provider")).toBeVisible()
        await expect(row.getByText("Local provider")).toBeVisible()
        await expect(row.queryByText("FAKE_PROVIDER")).not.toBeInTheDocument()
    },
}

/** A Settings change: who, when, where, and each field's old and new value. */
export const SettingsChange: Story = {
    parameters: {
        widgets: ["EntryContent", "Facts", "Fact", "Section", "ChangesTable", "Shortened"],
    },
    play: async () => {
        const view = await dialog()
        await expect(
            within(document.body).getByRole("dialog", {name: "Log entry 5,259"})
        ).toBeVisible()
        expect(
            view.getByText("Settings changed: Languages, Integrations and Voting Channels")
        ).toBeVisible()
        expect(view.getByLabelText("Statement kind: AdminChange")).toBeVisible()
        expect(view.getByLabelText("Event Type: USER")).toBeVisible()
        expect(view.getByLabelText("Log Type: INFO")).toBeVisible()
        // The log's zone, my time and UTC.
        expect(view.getByText(/10:21:37 AM GMT\+1/)).toBeVisible()
        expect(view.getByText(/4:21:37 AM EST · my time/)).toBeVisible()
        expect(view.getByText("2028-02-03T09:21:37Z UTC")).toBeVisible()
        expect(view.getByText("Rosa Marin (rosa.marin)")).toBeVisible()
        expect(view.getByText("Role admin-user")).toBeVisible()
        expect(view.getByText("Admin Portal (through Hasura)")).toBeVisible()
        expect(view.getByText("Tenant settings: Northwind Staff Association")).toBeVisible()
        expect(view.getByText("Updated")).toBeVisible()

        expect(view.getAllByRole("columnheader").map(({textContent}) => textContent)).toEqual([
            "Field",
            "Old value",
            "New value",
        ])
        const languages = changeRow(view, "settings.language_conf")
        expect(languages.getByText("Languages")).toBeVisible()
        expect(
            languages.getByText("enabled_language_codes: en, es; default_language_code: en")
        ).toBeVisible()
        const secret = changeRow(view, "settings.gapi_key")
        expect(secret.getByText("Google API key (Integrations)")).toBeVisible()
        expect(secret.getByText("Changed. Secret values are never logged.")).toBeVisible()
        const kiosk = changeRow(view, "voting_channels.kiosk")
        expect(kiosk.getByText("No")).toBeVisible()
        expect(kiosk.getByText("Yes")).toBeVisible()

        expect(view.getByText("Tenant log")).toBeVisible()
        expect(view.getByText("Rosa Marin's admin key")).toBeVisible()
        // Shortened on the line, whole in the title.
        expect(view.getByTitle(ADMIN_KEY)).toHaveTextContent("MCowBQYDK2VwAyEA9sLw…4W5c=")
        expect(view.getByTitle(SYSTEM_SIGNATURE)).toBeVisible()
    },
}

/** A long text keeps only its SHA-256 before and after; a field without a label shows its path. */
export const LongTextAsHashes: Story = {
    args: {entry: byKind("AdminChange", 5220)},
    play: async () => {
        const view = await dialog()
        const body = changeRow(view, "template.email.html_body")
        expect(body.getAllByText(/^SHA-256 [0-9a-f]{64}$/)).toHaveLength(2)
        const subject = changeRow(view, "template.email.subject")
        expect(subject.getByText("Your enrollment is approved")).toBeVisible()
        expect(view.getByText("Template: Enrollment approved")).toBeVisible()
    },
}

/** A value that was not set before shows as (none). */
export const RoleGiven: Story = {
    args: {entry: byKind("AdminChange", 5222)},
    play: async () => {
        const view = await dialog()
        const groups = changeRow(view, "groups")
        expect(groups.getByText("(none)")).toBeVisible()
        expect(groups.getByText("Staff")).toBeVisible()
        expect(view.getByText("Admin Portal (through Harvest)")).toBeVisible()
        expect(view.getByText("Granted")).toBeVisible()
        expect(view.getByText("Staff account: lena.ortiz")).toBeVisible()
    },
}

/** A change made in Keycloak's own console: the operator, the operation and the new value. */
export const ChangedInKeycloaksConsole: Story = {
    args: {entry: KEYCLOAK_CONSOLE_ENTRY},
    play: async () => {
        const view = await dialog()
        expect(view.getByText("Change in Keycloak")).toBeVisible()
        expect(view.getByText("Keycloak's admin console, outside the Admin Portal")).toBeVisible()
        expect(view.getByText("ops.lund · master")).toBeVisible()
        expect(view.getByText("security-admin-console · 203.0.113.41")).toBeVisible()
        expect(view.getByText("CREATE GROUP_MEMBERSHIP")).toBeVisible()
        expect(view.getByText("Security Officer")).toBeVisible()
        expect(view.getByText(/"path": "\/Security Officer"/)).toBeVisible()
        expect(view.getByText(/^users\/.*\/groups\//)).toBeVisible()
        expect(view.getByText("Ops Lund's admin key")).toBeVisible()
    },
}

/** What Step did in Keycloak for a change made in the portal: a SYSTEM entry. */
export const ChangedByStepsServiceAccount: Story = {
    args: {entry: byKind("KeycloakAdminEvent", 5221)},
    play: async () => {
        const view = await dialog()
        expect(
            view.getByText("Step's service account, for a change made in the Admin Portal")
        ).toBeVisible()
        expect(view.getByLabelText("Event Type: SYSTEM")).toBeVisible()
        expect(view.getByText("The log's system key only")).toBeVisible()
    },
}

/** The tenant log keeps a deleted event's last entry and state hash. */
export const DeletedElectionEvent: Story = {
    args: {entry: DELETED_EVENT_ENTRY},
    play: async () => {
        const view = await dialog()
        expect(view.getByText("The deleted election event's log")).toBeVisible()
        expect(view.getByText("18442")).toBeVisible()
        expect(view.getByTitle(STATE_HASH)).toBeVisible()
        expect(view.getByText(DELETED_EVENT_DATABASE)).toBeVisible()
        expect(view.getByText("The log's system key")).toBeVisible()
        expect(view.getByText(RETIRED_SYSTEM_KEY)).toBeVisible()
        expect(view.queryByText("system_public_key")).toBeNull()
        expect(
            view.getByText("Unloaded and kept until it is erased under the retention policy")
        ).toBeVisible()
        expect(view.getByText("Election event: Training 2027")).toBeVisible()
        expect(view.getByText("Admin Portal (a Windmill task)")).toBeVisible()
        expect(view.getByText("Deleted")).toBeVisible()
        expect(view.queryByText("Old and new values")).toBeNull()
    },
}

/** An import names the file it read: its SHA-256, the declared checksum and what it held. */
export const ImportedElectionEvent: Story = {
    args: {entry: IMPORTED_EVENT_ENTRY},
    parameters: {widgets: ["Mono"]},
    play: async () => {
        const view = await dialog()
        expect(view.getByText("The imported file")).toBeVisible()
        expect(view.getByText("Doesn't match the file")).toBeVisible()
        expect(view.getByText(IMPORTED_FILE_SHA256)).toBeVisible()
        expect(view.getByText(DECLARED_SHA256)).toBeVisible()
        expect(view.getByText("Candidates")).toBeVisible()
        expect(view.getByText("7")).toBeVisible()
        expect(view.getByText("Areas per contest")).toBeVisible()
        expect(view.queryByText("file_sha256")).toBeNull()
        expect(view.getByText("Imported")).toBeVisible()
    },
}

/** A lockout: the Keycloak event, the failures in a row, the client and the address. */
export const Lockout: Story = {
    args: {entry: LOCKOUT_ENTRY},
    parameters: {widgets: ["Mono"]},
    play: async () => {
        const view = await dialog()
        expect(view.getByText("Sign-in and account security")).toBeVisible()
        expect(view.getByText("USER_DISABLED_BY_TEMPORARY_LOCKOUT")).toBeVisible()
        expect(view.getByText("user_temporarily_disabled")).toBeVisible()
        expect(view.getByText("Failures in a row")).toBeVisible()
        expect(view.getByText("30")).toBeVisible()
        expect(view.getByText("admin-portal")).toBeVisible()
        expect(view.getByText("203.0.113.77")).toBeVisible()
        expect(view.getByText("openid-connect · code")).toBeVisible()
        expect(view.getByLabelText("Log Type: ERROR")).toBeVisible()
    },
}

/** A try at an account that doesn't exist: the name typed is not recorded. */
export const UnknownAccount: Story = {
    args: {entry: UNKNOWN_ACCOUNT_ENTRY},
    play: async () => {
        const view = await dialog()
        expect(view.getByText("Unknown account (the name typed is not recorded)")).toBeVisible()
        expect(view.getByText("user_not_found")).toBeVisible()
        expect(view.queryByText(/^User ID/)).toBeNull()
    },
}

export const Exported: Story = {
    args: {entry: EXPORT_ENTRY},
    play: async () => {
        const view = await dialog()
        expect(view.getByText("Export")).toBeVisible()
        expect(view.getByText("CSV")).toBeVisible()
        expect(
            view.getByText("One account, with its entries in every election event")
        ).toBeVisible()
        expect(view.getByText("rosa.marin")).toBeVisible()
        expect(view.getByText("14")).toBeVisible()
        expect(view.getByText(TENANT_LOG_ZONE)).toBeVisible()
        expect(view.getByText("2028-01-31T23:00:00Z")).toBeVisible()
        expect(view.getByText("Ana Vega's admin key")).toBeVisible()
    },
}

export const LogWriterStarted: Story = {
    args: {entry: WRITER_STARTED_ENTRY},
    play: async () => {
        const view = await dialog()
        expect(view.getByText("Log writer")).toBeVisible()
        expect(view.getByText("10.1.0")).toBeVisible()
        expect(view.getByText("5254")).toBeVisible()
        expect(view.getByText("The log's system key only")).toBeVisible()
    },
}

export const AdminPublicKey: Story = {
    args: {entry: byKind("AdminPublicKey", 5200)},
    play: async () => {
        const view = await dialog()
        expect(view.getByText("Published admin key")).toBeVisible()
        expect(view.getAllByTitle(ADMIN_KEY)).toHaveLength(2)
    },
}

/** An election event's entry: the same popup, in the event's log, with the kind's explanation. */
export const EventEntryWithItsExplanation: Story = {
    args: {
        entry: SEAL_ENTRY,
        log: {kind: ELogScope.EVENT, electionEventId: EVENT_ID},
        zone: "Asia/Manila",
        myZone: "Asia/Manila",
    },
    play: async () => {
        const view = await dialog()
        await expect(
            within(document.body).getByRole("dialog", {name: "Log entry 18,442"})
        ).toBeVisible()
        expect(view.getByText(SEALED)).toBeVisible()
        expect(view.getByText(`Seal hash: ${SEAL_HASH}`)).toBeVisible()
        expect(view.getByText("1340 of 1342 ballots counted.")).toBeVisible()
        expect(view.getByText("Election event log")).toBeVisible()
        expect(view.getByText(EVENT_ID)).toBeVisible()
        // The viewer is in the log's zone: no second time.
        expect(view.queryByText(/my time/)).toBeNull()
    },
}

const SIGNER_SPKI_SHA256 = "9d".repeat(32)
const SIGNER_CERTIFICATE_SHA256 = "c4".repeat(32)

/** A standard HSM/SoftHSM approval, with the details approve.rs records for a server-held key. */
const SERVER_HELD_APPROVAL: ILogRow = {
    id: 18460,
    created: 1833186301,
    statement_timestamp: 1833186300,
    statement_kind: "SigningRequestSigned",
    user_id: "",
    message: JSON.stringify({
        sender: {name: "", pk: ADMIN_KEY},
        system_signature: SYSTEM_SIGNATURE,
        user_id: null,
        username: "rosa.marin",
        statement: {
            head: {
                kind: "SigningRequestSigned",
                event_type: "USER",
                log_type: "INFO",
                description: "Signature by a server-held key on 7F3A-91C2: 1 of 2",
            },
            body: {
                Signing: {
                    kind: "SigningRequestSigned",
                    details_json: JSON.stringify({
                        algorithm: "ECDSA_P256_SHA256",
                        count: 1,
                        document_signature: null,
                        required: 2,
                        server_held_key: {
                            certificate_fingerprint_sha256: SIGNER_CERTIFICATE_SHA256,
                            spki_sha256: SIGNER_SPKI_SHA256,
                        },
                        signature: "MEUCIQDsignature",
                    }),
                },
            },
        },
    }),
}

/** The signer key a server-held approval recorded, apart from its certificate and the log keys. */
export const ServerHeldApprovalSignerKey: Story = {
    args: {
        entry: SERVER_HELD_APPROVAL,
        log: {kind: ELogScope.EVENT, electionEventId: EVENT_ID},
        zone: "UTC",
        myZone: "UTC",
    },
    play: async () => {
        const view = await dialog()
        expect(view.getByText("Approver's public key fingerprint (SHA-256)")).toBeVisible()
        expect(view.getByText(SIGNER_SPKI_SHA256, {exact: true})).toBeVisible()
        expect(
            view.getByText(
                "As this approval recorded it. Not the certificate fingerprint, the signature, a key in use today or the log's system signature."
            )
        ).toBeVisible()
        expect(view.queryByText(SIGNER_CERTIFICATE_SHA256)).toBeNull()
        expect(view.getByText("System signature")).toBeVisible()
        expect(view.getByTitle(SYSTEM_SIGNATURE)).toBeVisible()
    },
}

/** The tenant log shows no approver key, even for an entry that records one. */
export const ServerHeldApprovalInTheTenantLog: Story = {
    args: {entry: SERVER_HELD_APPROVAL},
    play: async () => {
        const view = await dialog()
        expect(view.getByText("System signature")).toBeVisible()
        expect(view.queryByText("Approver's public key fingerprint (SHA-256)")).toBeNull()
        expect(view.queryByText(SIGNER_SPKI_SHA256)).toBeNull()
    },
}

/** A message that isn't the JSON the popup knows is shown as it is. */
export const UnreadableMessage: Story = {
    args: {
        entry: {
            id: 7,
            created: 1833186098,
            statement_timestamp: 1833186097,
            statement_kind: "AdminChange",
            message: "not a JSON message",
        },
    },
    play: async () => {
        const view = await dialog()
        expect(view.getByText("not a JSON message")).toBeVisible()
        expect(view.getByLabelText("Statement kind: AdminChange")).toBeVisible()
        expect(view.queryByText("Log and signatures")).toBeNull()
        expect(view.queryByText("Who")).toBeNull()
    },
}

export const CloseButton: Story = {
    play: async ({args}) => {
        const view = await dialog()
        expect(view.getAllByRole("button")).toHaveLength(1)
        await userEvent.click(view.getByRole("button", {name: "Close"}))
        expect(args.onClose).toHaveBeenCalled()
    },
}

export const EscapeCloses: Story = {
    play: async ({args}) => {
        await dialog()
        await userEvent.keyboard("{Escape}")
        await waitFor(() => expect(args.onClose).toHaveBeenCalled())
    },
}

export const Closed: Story = {
    args: {entry: null},
    play: async () => {
        expect(within(document.body).queryByRole("dialog")).toBeNull()
    },
}

const READINESS_ENTRY: ILogRow = {
    id: 18443,
    statement_timestamp: 1833186097,
    statement_kind: "ReadinessVerified",
    message: JSON.stringify({
        user_id: "readiness-operator",
        username: "readiness.operator",
        system_signature: SYSTEM_SIGNATURE,
        statement: {
            head: {event_type: "USER", log_type: "INFO", description: "Legacy server description"},
            body: {
                Audit: {
                    details_json: JSON.stringify({
                        actor: {
                            user_id: "readiness-operator",
                            username: "readiness.operator",
                            role: "readiness-check",
                        },
                        report: {
                            passed: true,
                            checked_at: "2026-10-15T10:00:00Z",
                            checks: [
                                {
                                    kind: "configuration",
                                    passed: true,
                                    message: "Legacy configuration wording",
                                },
                                {
                                    kind: "certified_voters",
                                    passed: true,
                                    message: "Legacy registry wording",
                                },
                            ],
                            evidence: {
                                official: {
                                    event_id: EVENT_ID,
                                    configuration: {areas: ["Area A", "Area B"]},
                                    voters: {
                                        sha256: "ab".repeat(32),
                                        counts_by_area: {"Area A": 12, "Area B": 0},
                                    },
                                },
                                tested: {
                                    event_id: "tested-event",
                                    current_voter_counts: {"Area A": 12, "Area B": 0},
                                },
                            },
                        },
                    }),
                },
            },
        },
    }),
}

export const ReadinessEvidence: Story = {
    args: {entry: READINESS_ENTRY, log: {kind: ELogScope.EVENT, electionEventId: EVENT_ID}},
    play: async () => {
        const view = await dialog()
        await expect(view.getByText("ReadinessVerified")).toBeVisible()
        await expect(view.getByText(/tested-event/)).toBeVisible()
        await expect(view.getByText(/Areas: Area A, Area B/)).toBeVisible()
        await expect(view.getByText(/Voters by area: Area A: 12; Area B: 0/)).toBeVisible()
        // The translated label leads; the signed condition stays visible as recorded.
        await expect(
            view.getByText(
                "Passed: Both events match the same certified voter file and current counts by area. Recorded condition: “Legacy registry wording”"
            )
        ).toBeVisible()
        await expect(view.getByText("readiness.operator")).toBeVisible()
        // A person ran the check: the signed entry is theirs.
        expect(view.getByLabelText("Event Type: USER")).toBeVisible()
    },
}

// Entries recorded before the USER classification stay as signed, SYSTEM,
// and still name the operator in their details.
const SYSTEM_READINESS_ENTRY: ILogRow = {
    ...READINESS_ENTRY,
    message: READINESS_ENTRY.message?.replace('"event_type":"USER"', '"event_type":"SYSTEM"'),
}

export const ReadinessRecordedAsSystem: Story = {
    args: {entry: SYSTEM_READINESS_ENTRY, log: {kind: ELogScope.EVENT, electionEventId: EVENT_ID}},
    play: async () => {
        expect(SYSTEM_READINESS_ENTRY.message).toContain('"event_type":"SYSTEM"')
        const view = await dialog()
        expect(view.getByLabelText("Event Type: SYSTEM")).toBeVisible()
        await expect(view.getAllByText(/readiness\.operator/).length).toBeGreaterThan(0)
        await expect(view.getByText(/Recorded condition: “Legacy registry wording”/)).toBeVisible()
    },
}

// Historical signed payloads retain their original field names in storage.
const LEGACY_READINESS_ENTRY = {
    ...READINESS_ENTRY,
    message: READINESS_ENTRY.message
        ?.replaceAll("counts_by_area", "counts_by_post")
        .replaceAll("areas", "posts"),
}

export const ReadinessDistrictTerminology: Story = {
    args: {
        entry: LEGACY_READINESS_ENTRY,
        readinessTerminology: "districts",
        log: {kind: ELogScope.EVENT, electionEventId: EVENT_ID},
    },
    play: async () => {
        const original = LEGACY_READINESS_ENTRY.message
        const view = await dialog()
        await expect(view.getByText(/Districts: Area A, Area B/)).toBeVisible()
        await expect(view.getByText(/Voters by district: Area A: 12; Area B: 0/)).toBeVisible()
        await expect(
            view.getByText(
                "Passed: Both events match the certified district registry. Recorded condition: “Legacy registry wording”"
            )
        ).toBeVisible()
        await expect(view.queryByText(/counts_by_post/)).toBeNull()
        expect(LEGACY_READINESS_ENTRY.message).toBe(original)
        expect(LEGACY_READINESS_ENTRY.message).toContain("counts_by_post")
    },
}

export const ConfigurationPackageImport: Story = {
    args: {
        log: {kind: ELogScope.EVENT, electionEventId: EVENT_ID},
        entry: {
            ...SEAL_ENTRY,
            statement_kind: "ConfigurationPackageImported",
            message: JSON.stringify({
                user_id: "configuration-operator",
                username: "configuration.operator",
                statement: {
                    head: {
                        event_type: "USER",
                        log_type: "INFO",
                        description: `Configuration approved-configuration revision 9 imported from a signed package (manifest ${"ab".repeat(32)}, content_hash ${"cd".repeat(32)}).`,
                    },
                    body: {
                        ConfigurationPackageWithContentHash: [
                            EVENT_ID,
                            {
                                action: "Imported",
                                external_id: "approved-configuration",
                                revision: 9,
                                manifest_sha256: "ab".repeat(32),
                                content_hash: "cd".repeat(32),
                                design_digests: [],
                            },
                        ],
                    },
                },
            }),
        },
    },
    play: async () => {
        const view = await dialog()
        await expect(
            view.getByText(
                "Configuration approved-configuration revision 9 imported from a signed package.",
                {exact: true}
            )
        ).toBeVisible()
        await expect(view.getByText("Content hash", {exact: true})).toBeVisible()
        await expect(view.getByText("cd".repeat(32), {exact: true})).toBeVisible()
        await expect(view.getByText("ab".repeat(32), {exact: true})).toBeVisible()
    },
}

/** The dialog independently fetches keys and canonical proof bytes, then verifies in real WASM. */
export const PseudonymousReceived: Story = {
    ...atViewport(1440),
    parameters: {...atViewport(1440).parameters, widgets: ["PseudonymChip"]},
    args: {
        log: {kind: ELogScope.EVENT, electionEventId: ballotFixture.trusted.election_event_id},
        entry: {
            id: 18443,
            created: 1833186098,
            statement_timestamp: 1833186097,
            statement_kind: "BallotReceived",
            user_id: "",
            message: JSON.stringify({
                sender: {
                    name: ballotFixture.proof.pseudonym,
                    pk: ballotFixture.trusted.system_public_key,
                },
                system_signature: SYSTEM_SIGNATURE,
                user_id: null,
                username: ballotFixture.proof.pseudonym,
                ballot_id: ballotFixture.proof.ballot_id,
                election_id: ballotFixture.trusted.election_id,
                statement: {
                    head: {
                        event_type: "USER",
                        log_type: "INFO",
                        description: "Ballot received under a pseudonym",
                    },
                    body: {BallotReceived: {}},
                },
            }),
        },
    },
    play: async ({args}) => {
        const view = await dialog()
        await expect(await view.findByText("All four checks passed")).toBeVisible()
        const entries = view.getByRole("list", {
            name: "This ballot's entries, checked in this browser",
        })
        expect(within(entries).getAllByRole("listitem")).toHaveLength(2)
        expect(within(entries).getByText("This entry")).toBeVisible()
        expect(view.getByText("Voter key")).toBeVisible()
        expect(entries.querySelectorAll('[data-check-state="passed"]')).toHaveLength(2)
        expect(
            entries.querySelector('[aria-current="true"]')?.getAttribute("data-entry-kind")
        ).toBe(args.entry?.statement_kind)
        if (!args.withoutMetadata)
            expect(view.getByTitle("gTl3Dqh9F19Wo1Rmw0x+zMuNipG07jeiXfYPW4/Js5Q=")).toBeVisible()
        expect(view.queryByRole("button", {name: "Try again"})).toBeNull()
        expect(view.getByRole("button", {name: "Download signed log entries"})).toBeVisible()
        expect(graphql.calls.map(({name}) => name).sort()).toEqual([
            "BallotBoxEntry",
            "BallotBoxKeys",
        ])
        expect(
            graphql.calls.every(({headers}) => headers["x-hasura-role"] === IPermissions.LOGS_READ)
        ).toBe(true)
        const element = within(document.body).getByRole("dialog")
        expect(element.scrollWidth).toBeLessThanOrEqual(element.clientWidth + 1)
    },
}

export const PseudonymousCast: Story = {
    ...PseudonymousReceived,
    args: {
        ...PseudonymousReceived.args,
        entry: {
            id: 18445,
            statement_timestamp: 1833186225,
            statement_kind: "CastVote",
            message: JSON.stringify({
                sender: {
                    name: ballotFixture.proof.pseudonym,
                    pk: ballotFixture.trusted.system_public_key,
                },
                username: ballotFixture.proof.pseudonym,
                ballot_id: ballotFixture.proof.ballot_id,
                election_id: ballotFixture.trusted.election_id,
                statement: {
                    head: {
                        event_type: "USER",
                        log_type: "INFO",
                        description: "Ballot cast under a pseudonym.",
                    },
                    body: {PrivacyCastVote: {}},
                },
            }),
        },
    },
}

export const BallotWithoutDisplayMetadata: Story = {
    ...PseudonymousReceived,
    args: {...PseudonymousReceived.args, withoutMetadata: true},
}

export const BallotWithFailedCastCheck: Story = {
    ...PseudonymousCast,
    args: {...PseudonymousCast.args, tamperedCast: true},
    play: async () => {
        const view = await dialog()
        await expect(await view.findByText("Do not rely on this entry.")).toBeVisible()
        const list = view.getByRole("list")
        expect(list.querySelector('[data-entry-kind="BallotReceived"]')).toHaveAttribute(
            "data-check-state",
            "passed"
        )
        expect(list.querySelector('[data-entry-kind="CastVote"]')).toHaveAttribute(
            "data-check-state",
            "failed"
        )
        expect(view.queryByText("All four checks passed")).toBeNull()
        expect(view.getByRole("button", {name: "Download signed log entries"})).toBeVisible()
    },
}

export const BallotProofUnavailable: Story = {
    ...PseudonymousReceived,
    args: {...PseudonymousReceived.args, proofError: true},
    play: async () => {
        const view = await dialog()
        await expect(
            await view.findByText(
                "The signed entries or published keys could not be loaded. Try again."
            )
        ).toBeVisible()
        await userEvent.click(view.getByRole("button", {name: "Try again"}))
        await waitFor(() => expect(graphql.calls).toHaveLength(4))
        expect(view.queryByText("All four checks passed")).toBeNull()
    },
}

/** Resolution shows the requester, code and reason, while the answer is absent. */
export const PseudonymResolved: Story = {
    ...atViewport(1440),
    args: {
        log: {kind: ELogScope.EVENT, electionEventId: EVENT_ID},
        entry: {
            id: 18444,
            created: 1833186098,
            statement_timestamp: 1833186097,
            statement_kind: "PseudonymResolved",
            user_id: "investigator",
            message: JSON.stringify({
                sender: {name: "election-reviewer", pk: ADMIN_KEY},
                system_signature: SYSTEM_SIGNATURE,
                user_id: "investigator",
                username: "election-reviewer",
                statement: {
                    head: {
                        event_type: "USER",
                        log_type: "INFO",
                        description: "Pseudonym resolved: Authorized election protest review",
                    },
                    body: {
                        PseudonymResolved: {
                            pseudonym: "7QKM-2HXD",
                            reason: "Authorized election protest review",
                        },
                    },
                },
            }),
        },
    },
    play: async () => {
        const view = await dialog()
        expect(view.getByText("Who").parentElement).toHaveTextContent("election-reviewer")
        expect(view.getByText("7QKM-2HXD")).toBeVisible()
        expect(view.getByText("Authorized election protest review")).toBeVisible()
        expect(view.getByText(/The answer went only to the person who asked/)).toBeVisible()
        expect(view.queryByText("voter_id")).toBeNull()
        expect(graphql.calls).toHaveLength(0)
        const element = within(document.body).getByRole("dialog")
        expect(element.scrollWidth).toBeLessThanOrEqual(element.clientWidth + 1)
    },
}

/** A historical entry can display a backfilled name without rewriting its message. */
export const HistoricalPseudonymResolved: Story = {
    ...PseudonymResolved,
    args: {
        ...PseudonymResolved.args,
        entry: {
            ...PseudonymResolved.args!.entry!,
            username: "election-reviewer",
            message: JSON.stringify({
                ...JSON.parse(PseudonymResolved.args!.entry!.message!),
                username: null,
            }),
        },
    },
}

/** A received-only ballot is verifiable before a cast entry exists. */
export const ReceivedBeforeCast: Story = {
    ...atViewport(1440),
    args: {...PseudonymousReceived.args, pendingCast: true},
    play: async () => {
        const view = await dialog()
        await expect(await view.findByText("Still being added to the log")).toBeVisible()
        expect(
            view.getByRole("list").querySelector('[data-entry-kind="BallotReceived"]')
        ).toHaveAttribute("data-check-state", "passed")
        expect(view.getByText("Not in the log yet.")).toBeVisible()
        await userEvent.click(view.getByRole("button", {name: "Try again"}))
        await waitFor(() => expect(graphql.calls).toHaveLength(4))
        expect(graphql.calls.filter(({name}) => name === "BallotBoxEntry")).toHaveLength(2)
        expect(graphql.calls.filter(({name}) => name === "BallotBoxKeys")).toHaveLength(2)
        expect(view.queryByText("A check failed")).toBeNull()
        const element = within(document.body).getByRole("dialog")
        expect(element.scrollWidth).toBeLessThanOrEqual(element.clientWidth + 1)
    },
}

export const PseudonymousReceivedPhone: Story = {
    ...PseudonymousReceived,
    ...atViewport(390),
}

export const PseudonymousReceivedTablet: Story = {
    ...PseudonymousReceived,
    ...atViewport(820),
}

export const PseudonymousCastPhone: Story = {
    ...PseudonymousCast,
    ...atViewport(390),
}

export const PseudonymousCastTablet: Story = {
    ...PseudonymousCast,
    ...atViewport(820),
}

export const PseudonymResolvedPhone: Story = {
    ...PseudonymResolved,
    ...atViewport(390),
}

export const PseudonymResolvedTablet: Story = {
    ...PseudonymResolved,
    ...atViewport(820),
}

export const ReceivedBeforeCastPhone: Story = {
    ...ReceivedBeforeCast,
    ...atViewport(390),
}

export const ReceivedBeforeCastTablet: Story = {
    ...ReceivedBeforeCast,
    ...atViewport(820),
}
