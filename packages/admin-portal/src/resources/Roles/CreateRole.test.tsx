/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {act, fireEvent, render, screen, waitFor} from "@testing-library/react"
import "@testing-library/jest-dom"
import type {GridColDef} from "@mui/x-data-grid"
import type {IPermission} from "@sequentech/ui-core"
import en from "@/translations/en"
import {IPermissions} from "@/types/keycloak"
import {CreateRole} from "./CreateRole"
import {permissionQuickFilter} from "./permissionQuickFilter"

type PermissionRow = {id: string; name: string; displayName?: string; active: boolean}

const mockGrid: {rows: PermissionRow[]; columns: GridColDef[]} = {rows: [], columns: []}
// The grid itself is MUI's; this stand-in records what CreateRole hands it and
// renders each row's Active cell so a test can toggle a permission.
jest.mock("@mui/x-data-grid", () => ({
    GridToolbar: () => null,
    DataGrid: ({rows, columns}: {rows: PermissionRow[]; columns: GridColDef[]}) => {
        mockGrid.rows = rows
        mockGrid.columns = columns
        const active = columns.find((column) => column.field === "active")!
        return require("react").createElement(
            "ul",
            {"aria-label": "permissions"},
            rows.map((row) =>
                require("react").createElement(
                    "li",
                    {"key": row.id, "aria-label": row.displayName},
                    active.renderCell!({row, value: row.active} as never)
                )
            )
        )
    },
}))

const mockCreate = jest.fn()
const mockNotify = jest.fn()
jest.mock("@apollo/client", () => ({
    gql: jest.fn(),
    useMutation: () => [mockCreate],
}))
const mockLabels = en.translations.usersAndRolesScreen.permissions as Record<string, string>
jest.mock("react-i18next", () => ({
    useTranslation: () => ({
        t: (key: string) => {
            const prefix = "usersAndRolesScreen.permissions."
            return key.startsWith(prefix) ? mockLabels[key.slice(prefix.length)] : key
        },
    }),
}))
jest.mock("react-admin", () => ({
    useNotify: () => mockNotify,
    useRefresh: () => jest.fn(),
    // A real form, so a test can submit it the way the Save button does.
    SimpleForm: ({
        children,
        toolbar,
        onSubmit,
    }: React.PropsWithChildren<{toolbar?: React.ReactNode; onSubmit?: () => void}>) =>
        require("react").createElement(
            "form",
            {
                "aria-label": "role",
                "onSubmit": (event: Event) => {
                    event.preventDefault()
                    onSubmit?.()
                },
            },
            children,
            toolbar
        ),
    SaveButton: () => require("react").createElement("button", {type: "submit"}, "save"),
}))
jest.mock("@/providers/TenantContextProvider", () => ({useTenantStore: () => ["tenant-a"]}))
jest.mock("@/providers/AuthContextProvider", () => ({
    AuthContext: require("react").createContext({isAuthorized: () => false}),
}))

const permission = (name: string, index: number): IPermission => ({
    id: `permission-${index}`,
    name,
    attributes: {},
})
const permissions = [
    permission(IPermissions.SIGN_CHANGE_SIGNING_RULES, 1),
    permission(IPermissions.SIGN_OPEN_VOTING, 2),
    // Keycloak's default role, not an admin permission: the editor leaves it out.
    permission("offline_access", 3),
]

/** The canonical names of the rows the grid keeps for a quick-filter term. */
const quickFiltered = (term: string) => {
    const applies = permissionQuickFilter(term)
    return mockGrid.rows
        .filter((row) => !applies || applies(row.displayName, row))
        .map((row) => row.name)
}

describe("CreateRole permission grid", () => {
    beforeEach(() => {
        jest.clearAllMocks()
        mockCreate.mockResolvedValue({data: {create_role: {id: "role-1"}}})
    })

    it("lists known permissions by translated label, keeping the canonical name", () => {
        render(<CreateRole permissions={permissions} />)

        expect(mockGrid.rows).toEqual([
            {
                id: "permission-1",
                name: "sign-change-signing-rules",
                attributes: {},
                displayName: "Sign: change the protected actions settings",
                active: false,
            },
            {
                id: "permission-2",
                name: "sign-open-voting",
                attributes: {},
                displayName: "Sign: open voting",
                active: false,
            },
        ])
        expect(mockGrid.columns[0]).toMatchObject({
            field: "displayName",
            getApplyQuickFilterFn: permissionQuickFilter,
        })
    })

    it("finds a permission by its canonical name or its label, in any case", () => {
        render(<CreateRole permissions={permissions} />)

        expect(quickFiltered("SIGN-CHANGE-SIGNING-RULES")).toEqual(["sign-change-signing-rules"])
        expect(quickFiltered("pRoTeCtEd AcTiOnS")).toEqual(["sign-change-signing-rules"])
        expect(quickFiltered("sign")).toEqual(["sign-change-signing-rules", "sign-open-voting"])
        expect(quickFiltered("offline")).toEqual([])
        expect(quickFiltered("tally")).toEqual([])
    })

    it("creates the role with the canonical names of the toggled permissions", async () => {
        render(<CreateRole permissions={permissions} />)
        const checkbox = activeCheckbox("Sign: change the protected actions settings")

        fireEvent.click(checkbox)
        await waitFor(() => expect(mockGrid.rows[0].active).toBe(true))
        await act(async () => {
            fireEvent.submit(screen.getByRole("form", {name: "role"}))
        })

        expect(mockCreate).toHaveBeenCalledWith({
            variables: {
                tenantId: "tenant-a",
                role: expect.objectContaining({permissions: ["sign-change-signing-rules"]}),
            },
        })
    })

    it("drops a permission toggled off again", async () => {
        render(<CreateRole permissions={permissions} />)
        const label = "Sign: open voting"

        fireEvent.click(activeCheckbox(label))
        await waitFor(() => expect(mockGrid.rows[1].active).toBe(true))
        fireEvent.click(activeCheckbox(label))
        await waitFor(() => expect(mockGrid.rows[1].active).toBe(false))
        await act(async () => {
            fireEvent.submit(screen.getByRole("form", {name: "role"}))
        })

        expect(mockCreate).toHaveBeenCalledWith({
            variables: {
                tenantId: "tenant-a",
                role: expect.objectContaining({permissions: []}),
            },
        })
    })
})

/** The Active checkbox of the permission row with this label. */
function activeCheckbox(label: string): HTMLElement {
    const item = screen.getByRole("listitem", {name: label})
    return item.querySelector("input[type=checkbox]") as HTMLElement
}
