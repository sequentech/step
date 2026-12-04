// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
const {test} = require("node:test")
const assert = require("node:assert/strict")
const {readFileSync} = require("node:fs")
const {resolve} = require("node:path")
const yaml = require("js-yaml")

const tenantMetadata = yaml.load(
    readFileSync(
        resolve(
            __dirname,
            "../metadata/databases/backend-db/tables/sequent_backend_tenant.yaml"
        ),
        "utf8"
    )
)

for (const role of ["user", "unauthorized"]) {
    test(`${role} select on sequent_backend_tenant excludes settings`, () => {
        const permission = tenantMetadata.select_permissions.find(
            (entry) => entry.role === role
        )
        assert.ok(
            permission,
            `sequent_backend_tenant has no select permission for role ${role}`
        )
        const {columns} = permission.permission
        assert.ok(columns.includes("id"))
        assert.ok(columns.includes("slug"))
        assert.ok(!columns.includes("settings"))
    })
}
