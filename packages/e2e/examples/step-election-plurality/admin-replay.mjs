// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {editForm} from "./admin-forms.mjs"
import assert from "node:assert/strict"
import {readFileSync} from "node:fs"
import {chromium} from "playwright-core"

const portal = "http://localhost:3002"
const issuer = "http://keycloak:8090"
const timeout = 30_000
let stage = "read synthetic inspection fixture"

async function inspect() {
    const {form, tenant, event, eventName, user, password, code} = JSON.parse(readFileSync(0, "utf8"))
    const uuid = /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/
    assert(uuid.test(tenant) && uuid.test(event) && /^Council election [0-9a-f]{12}$/.test(eventName))
    assert(typeof user === "string" && user && typeof password === "string" && password)
    assert(/^\d{6}$/.test(code))
    stage = "connect to the private browser"
    const browser = await chromium.connect("ws://voting-portal:3333/", {
        timeout, headers: {"x-playwright-launch-options": JSON.stringify({headless: true})},
    })
    try {
        const context = await browser.newContext({locale: "en-US", viewport: {width: 1280, height: 900}})
        const page = await context.newPage()
        page.setDefaultTimeout(timeout)
        page.setDefaultNavigationTimeout(timeout)
        const loc = selector => page.locator(selector)
        const realmPath = "/realms/tenant-" + tenant + "/"
        const checkAction = async (selector, expectedPath) => {
            const current = new URL(page.url())
            const target = new URL(await loc(selector).getAttribute("action"), current)
            assert.equal(current.origin, issuer)
            assert(current.pathname.startsWith(realmPath))
            assert.equal(target.origin, issuer)
            assert.equal(target.pathname, realmPath + expectedPath)
        }

        stage = "sign in via the synthetic tenant's original Admin Portal"
        await page.goto(portal + "/")
        await loc("#kc-login").waitFor()
        await checkAction("#kc-form-login", "login-actions/authenticate")
        await loc('input[name="username"]').fill(user)
        await loc('input[name="password"]').fill(password)
        await loc("#kc-login").click()
        const layout = loc("#root .layout")
        const otp = loc("#kc-message-code-login-form")
        await layout.or(otp).first().waitFor()
        if (await otp.isVisible()) {
            await checkAction("#kc-message-code-login-form", "login-actions/authenticate")
            await otp.locator(".otp-input").first().click()
            await page.keyboard.type(code)
            await loc("#kc-form-submit").click()
        }
        await layout.waitFor()
        assert.equal(new URL(page.url()).origin, portal)

        if (form) {
            stage = "save and reopen an isolated synthetic election form"
            await editForm(page, {event, eventName, ...form})
            return
        }
        stage = "open and read the exact replayed event page"
        const route = "/sequent_backend_election_event/" + event
        // Read-only: after sign-in, navigate to the normal event route, never submit a mutation.
        await page.goto(portal + route)
        await page.waitForURL(url => url.origin === portal && url.pathname === route)
        await layout.waitFor()
        await page.getByRole("tab", {name: "Data", exact: true}).waitFor()
        await page.getByText(eventName, {exact: true}).first().waitFor({state: "visible"})
    } finally {
        await browser.close()
    }
}

try {
    await inspect()
} catch {
    // Static stages only: no auth URLs, credentials, ids, screenshots or browser traces.
    console.error("Admin replay check failed: " + stage)
    process.exitCode = 1
}
