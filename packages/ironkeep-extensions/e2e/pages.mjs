// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// node pages.mjs [ADDRESS_OF_THE_SERVER [ADDRESS_OF_THE_STAND_INS]]: opens pages of the development realms in Chromium,
// wide and narrow. Their own policy must block nothing, and they must fit into the window. Needs `stack.sh up ironkeep`, a
// server with the web interface of Ironkeep, and the packages of ../web.
import {createRequire} from "node:module"

const {chromium} = createRequire(new URL("../web/package.json", import.meta.url))("playwright")
const [server = "http://127.0.0.1:18200", others = "http://127.0.0.1:18210"] = process.argv.slice(2)
const TENANT = "tenant-90505c8a-23a9-4cdf-a26b-4e19f6a097d5"
const EVENT = `${TENANT}-event-33f18502-a67c-4853-8333-a58630663559`
const SIZES = {wide: {width: 1280, height: 900}, narrow: {width: 390, height: 844}}
const HOME = "http://127.0.0.1:3000/"

const form = {grant_type: "password", client_id: "admin-cli", username: "admin", password: "admin"}
const admin = async (method, path, body) => {
    // Tokens of administrators are short-lived, so every request has one of its own
    const token = `${server}/realms/master/protocol/openid-connect/token`
    const {access_token} = await (await fetch(token, {method: "POST", body: new URLSearchParams(form)})).json()
    const headers = {Authorization: `Bearer ${access_token}`, "Content-Type": "application/json"}
    const answer = await fetch(`${server}/admin/realms/${path}`, {method, headers, body: JSON.stringify(body)})
    if (!answer.ok) throw new Error(`${method} ${path}: ${answer.status} ${await answer.text()}`)
    return answer
}
const made = async (path, body) => (await admin("POST", path, body)).headers.get("location").split("/").at(-1)

/** An application with a scan of a document after the password, and somebody who may log in there. */
const name = `pages-${Date.now()}`
const flows = `${EVENT}/authentication`
const flow = await made(`${flows}/flows`, {alias: name, providerId: "basic-flow", topLevel: true, builtIn: false})
for (const provider of ["auth-username-password-form", "scanovate-authenticator"]) {
    await admin("POST", `${flows}/flows/${name}/executions/execution`, {provider})
    const steps = await (await admin("GET", `${flows}/flows/${name}/executions`)).json()
    const step = steps.find(({providerId}) => providerId === provider)
    await admin("PUT", `${flows}/flows/${name}/executions`, {...step, requirement: "REQUIRED"})
    if (provider !== "scanovate-authenticator") continue
    const config = {
        "liveness-url": `${others}/scan`, "liveness-secret": name, "ocr-types": '{"default":"passport"}',
        "face-match-url": others, "document-liveness-url": others,
    }
    await admin("POST", `${flows}/executions/${step.id}/config`, {alias: name, config})
}
const app = {publicClient: true, standardFlowEnabled: true, redirectUris: [`${HOME}*`]}
const scan = await made(`${EVENT}/clients`, {...app, clientId: name, authenticationFlowBindingOverrides: {browser: flow}})
const credentials = [{type: "password", value: "Correct-Horse-7", temporary: false}]
const person = await made(`${EVENT}/users`, {username: name, enabled: true, credentials})

const address = (realm, client, path = "auth") => {
    const query = {client_id: client, redirect_uri: HOME, response_type: "code", scope: "openid",
        code_challenge: "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM", code_challenge_method: "S256"}
    return `${server}/realms/${realm}/protocol/openid-connect/${path}?${new URLSearchParams(query)}`
}
const PAGES = {
    "login of voters": (page) => page.goto(address(EVENT, name)),
    "registration of voters": (page) => page.goto(address(EVENT, name, "registrations")),
    "login of administrators": (page) => page.goto(`${server}/realms/${TENANT}/account/`),
    "page of the camera": async (page) => {
        await page.goto(address(EVENT, name))
        await page.locator("input[name=username]").fill(name)
        await page.locator("input[name=password]").fill("Correct-Horse-7")
        const scanner = page.waitForResponse((answer) => answer.url().startsWith(`${others}/scan`), {timeout: 15_000})
        await page.locator("button[type=submit]").first().click()
        await scanner
    },
}

const browser = await chromium.launch()
let failed = false
try {
    for (const [what, open] of Object.entries(PAGES)) {
        for (const [size, viewport] of Object.entries(SIZES)) {
            const page = await browser.newPage({viewport})
            const wrong = []
            page.on("console", (said) => said.type() === "error" && wrong.push(said.text()))
            page.on("pageerror", (error) => wrong.push(error.message))
            await open(page).catch((error) => wrong.push(error.message))
            await page.locator("form, iframe").first().waitFor().catch(() => wrong.push("nothing to fill in"))
            const over = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)
            if (over > 0) wrong.push(`${over} pixels wider than the window`)
            console.log(wrong.length ? "FAILED" : "ok", `${what}, ${size}`, ...wrong)
            failed ||= wrong.length > 0
            await page.close()
        }
    }
} finally {
    await browser.close()
    await admin("DELETE", `${EVENT}/users/${person}`)
    await admin("DELETE", `${EVENT}/clients/${scan}`)
    await admin("DELETE", `${flows}/flows/${flow}`)
}
process.exitCode = failed ? 1 : 0
