// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

// sequentech/meta#15627: applications.credentials holds the applicant's
// password hash and salt. Only windmill reads it, straight from PostgreSQL,
// so no Hasura role may select, insert or update it.
const {test} = require("node:test")
const assert = require("node:assert/strict")
const {readFileSync} = require("node:fs")
const {resolve} = require("node:path")
const yaml = require("js-yaml")

const metadata = yaml.load(
    readFileSync(
        resolve(
            __dirname,
            "../metadata/databases/backend-db/tables/sequent_backend_applications.yaml"
        ),
        "utf8"
    )
)

for (const operation of ["select", "insert", "update"]) {
    const permissions = metadata[`${operation}_permissions`] ?? []
    test(`applications has ${operation} permissions to check`, () => {
        assert.ok(permissions.length > 0)
    })
    for (const {role, permission} of permissions) {
        test(`${role} cannot ${operation} applications.credentials`, () => {
            const columns = permission.columns
            assert.ok(
                Array.isArray(columns),
                "an explicit column list, not '*'"
            )
            assert.ok(!columns.includes("credentials"))
        })
    }
}

test("no computed field exposes applications.credentials", () => {
    for (const field of metadata.computed_fields ?? []) {
        assert.ok(!/credential/i.test(field.name), field.name)
    }
})
