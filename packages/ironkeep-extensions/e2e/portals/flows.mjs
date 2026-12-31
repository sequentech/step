// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// flows.mjs [NAME..]: drives the built portals in a browser as people would. Pictures go to $PORTALS/shots.
// Each flow has a browser context of its own. What a page asks of Ironkeep and Hasura is kept, and what was refused is
// printed, so that a flow that fails says why. $PLAYWRIGHT_FROM is a folder whose node_modules have playwright.
// No token and no password is printed.

import {createRequire} from "node:module"
import {mkdirSync} from "node:fs"

const {chromium} = createRequire(`${process.env.PLAYWRIGHT_FROM}/`)("playwright")
const TENANT = "90505c8a-23a9-4cdf-a26b-4e19f6a097d5"
const EVENT = "33f18502-a67c-4853-8333-a58630663559"
const [ADMIN, VOTING, SERVER] = ["http://localhost:18220", "http://localhost:18221", "http://localhost:18230"]
const ADMINS = `tenant-${TENANT}`
const VOTERS = `tenant-${TENANT}-event-${EVENT}`
const OTHERS = "http://localhost:18210/_log"
const CODE = "input[name=code], input[autocomplete=one-time-code]"
const SHOTS = `${process.env.PORTALS}/shots`
mkdirSync(SHOTS, {recursive: true})

const claims = (token) => JSON.parse(Buffer.from(token.split(".")[1], "base64url").toString())
const must = (condition, text) => {
    if (!condition) throw new Error(text)
}

class Person {
    constructor(name, context, page) {
        Object.assign(this, {name, context, page, shots: 0, refused: [], tokens: [], answers: []})
        page.on("pageerror", (error) => this.refused.push(`error in the page: ${error.message.slice(0, 200)}`))
        page.on("response", async (response) => {
            const url = response.url().split("?")[0]
            const method = response.request().method()
            if (response.status() >= 400) this.refused.push(`${response.status()} ${method} ${url}`)
            if (method !== "POST") return
            if (url.endsWith("/token") && response.ok()) this.tokens.push(await response.json().catch(() => ({})))
            if (url.endsWith("/graphql")) {
                const operation = response.request().postDataJSON()?.operationName
                const body = await response.json().catch(() => ({}))
                this.answers.push({operation, errors: body.errors?.map((error) => error.message), data: body.data})
            }
        })
    }

    async shot(what) {
        await this.page.screenshot({path: `${SHOTS}/${this.name}-${++this.shots}-${what}.png`})
    }

    async token(count = 1) {
        for (let n = 0; this.tokens.length < count && n < 150; n++) await this.page.waitForTimeout(100)
        must(this.tokens.length >= count, `no token number ${count}`)
        return this.tokens[count - 1]
    }

    // The code of the newest mail to somebody that came after the one numbered `last`
    async code(address, last) {
        for (let n = 0; n < 100; n++) {
            const {entries} = await (await this.context.request.get(OTHERS)).json()
            const mail = entries.filter((entry) => entry.kind === "mail" && entry.n > last && JSON.stringify(entry).includes(address)).at(-1)
            const code = mail && JSON.stringify(mail.text ?? mail).match(/\b\d{6}\b/)?.[0]
            if (code) return code
            await this.page.waitForTimeout(100)
        }
        throw new Error("no mail with a code came")
    }

    async loginWithCode(username, password, address) {
        const {last} = await (await this.context.request.get(OTHERS)).json()
        await this.login(username, password)
        const field = this.page.locator(CODE).first()
        await field.waitFor({state: "attached", timeout: 10000}).catch(async () => {
            await this.shot("instead-of-code")
            throw new Error(`no page asks for a code: ${(await this.page.locator("body").innerText()).slice(0, 120).replaceAll("\n", " ")}`)
        })
        await this.shot("code")
        await field.fill(await this.code(address, last))
        // The page may send the form by itself after the last digit
        await field.press("Enter").catch(() => {})
    }

    async login(username, password) {
        await this.page.locator("input[name=username]").waitFor({timeout: 15000})
        await this.shot("login")
        await this.page.locator("input[name=username]").fill(username)
        await this.page.locator("input[name=password]").fill(password)
        await this.page.locator("input[name=password]").press("Enter")
    }
}

const openAdmin = async (person) => {
    await person.page.goto(ADMIN)
    if (process.env.E2E_WITHOUT_CODES) await person.login("admin", "admin")
    else await person.loginWithCode("admin", "admin", "admin@example.org")
    return person.token()
}

const openVoting = async (person, voter = "voter1", query = "") => {
    await person.page.goto(`${VOTING}/tenant/${TENANT}/event/${EVENT}/login${query}`)
    await person.login(voter, "correct horse")
}

const FLOWS = {
    async "admin-login"(person) {
        const token = await openAdmin(person)
        const hasura = claims(token.access_token)["https://hasura.io/jwt/claims"]
        must(hasura?.["x-hasura-tenant-id"] === TENANT, "the token names no tenant for Hasura")
        await person.page.waitForTimeout(5000)
        await person.shot("home")
        const answered = person.answers.filter((answer) => !answer.errors).map((answer) => answer.operation)
        must(answered.length, "Hasura answered nothing")
        return `role ${hasura["x-hasura-default-role"]}, ${hasura["x-hasura-allowed-roles"].length} allowed roles; Hasura answered ${[...new Set(answered)].join(", ")}`
    },
    async "admin-renewal"(person) {
        const first = await openAdmin(person)
        const renewed = await person.context.request.post(`${SERVER}/realms/${ADMINS}/protocol/openid-connect/token`, {
            form: {grant_type: "refresh_token", client_id: "admin-portal", refresh_token: first.refresh_token},
        })
        must(renewed.ok(), `the renewal was answered with ${renewed.status()}`)
        const [old, fresh] = [claims(first.access_token), claims((await renewed.json()).access_token)]
        must(old.jti !== fresh.jti && old.sid === fresh.sid, "not a new token of the same session")
        return "asked as the portal asks, not by waiting for its timer"
    },
    async "admin-users"(person) {
        await openAdmin(person)
        await person.page.waitForTimeout(3000)
        await person.page.goto(`${ADMIN}/user-roles`)
        // A name that is nowhere else on the page: the rows are there, not only the answer
        await person.page.getByRole("cell", {name: "api-user"}).waitFor({timeout: 45000})
        await person.shot("users")
        const calls = person.answers.filter((answer) => /user|role/i.test(answer.operation ?? ""))
        must(calls.length, "the page asked for no users")
        const failed = calls.filter((call) => call.errors)
        must(!failed.length, failed.map((call) => `${call.operation}: ${call.errors}`).join("; "))
        const users = calls.find((call) => call.operation === "getUsers")?.data?.get_users?.items ?? []
        must(users.some((user) => user.username === "admin"), "the list does not have the user admin")
        return `${users.length} users in the list; ${calls.map((call) => call.operation).join(", ")}`
    },
    async "admin-logout"(person) {
        const token = await openAdmin(person)
        await person.page.waitForTimeout(4000)
        await person.page.locator("header button").last().click()
        await person.shot("menu")
        await person.page.getByText(/log ?out/i).first().click()
        const sure = person.page.getByRole("dialog").getByRole("button", {name: /log ?out|ok|yes/i})
        await sure.click({timeout: 3000}).catch(() => {})
        await person.page.locator("input[name=username]").waitFor({timeout: 15000})
        await person.shot("after")
        const again = await person.context.request.post(`${SERVER}/realms/${ADMINS}/protocol/openid-connect/token`, {
            form: {grant_type: "refresh_token", client_id: "admin-portal", refresh_token: token.refresh_token},
        })
        must(again.status() === 400, `the old session still gives tokens: ${again.status()}`)
        return "the old refresh token is refused"
    },
    async "voter-login"(person) {
        await openVoting(person)
        const token = await person.token()
        const hasura = claims(token.access_token)["https://hasura.io/jwt/claims"]
        must(hasura?.["x-hasura-area-id"], "the token names no area for Hasura")
        await person.page.waitForTimeout(5000)
        await person.shot("home")
        return `role ${hasura["x-hasura-default-role"]}, claims ${Object.keys(hasura).join(" ")}`
    },
    async "voter-ballot"(person) {
        await openVoting(person)
        const hasura = claims((await person.token()).access_token)["https://hasura.io/jwt/claims"]
        must(hasura["x-hasura-election-event-id"] === EVENT, "the token names no election event")
        must(hasura["authorized-election-ids"]?.length, "the token names no elections")
        const vote = person.page.getByRole("button", {name: /vote/i}).first()
        await vote.waitFor({timeout: 15000}).catch(() => {})
        await person.shot("elections")
        await vote.click({timeout: 2000})
        const start = person.page.getByRole("link", {name: /start voting/i}).or(person.page.getByRole("button", {name: /start voting/i})).first()
        await start.waitFor({timeout: 10000}).catch(() => {})
        await person.shot("start")
        // A key for demonstrations: the portal says so first
        await person.page.getByRole("button", {name: /will not be cast/i}).click({timeout: 5000})
        await start.click({timeout: 2000})
        await person.page.getByText("Anna Example").first().waitFor({timeout: 15000}).catch(() => {})
        await person.shot("ballot")
        must(await person.page.getByText("Anna Example").count(), `no candidates: ${(await person.page.locator("body").innerText()).slice(0, 200).replaceAll("\n", " ")}`)
        return "from the login to the candidates; no vote was cast"
    },
    async "voter-code"(person) {
        await person.page.goto(`${VOTING}/tenant/${TENANT}/event/${EVENT}/login`)
        await person.loginWithCode("voter2", "correct horse", "voter2@example.org")
        await person.token()
        await person.shot("home")
        return "with the code from the mail"
    },
    async "voter-language"(person) {
        await person.page.goto(`${VOTING}/tenant/${TENANT}/event/${EVENT}/login?lang=es`)
        await person.page.locator("input[name=username]").waitFor({timeout: 15000})
        await person.shot("login")
        const asked = new URL(person.page.url()).searchParams.get("ui_locales")
        const lang = await person.page.locator("html").getAttribute("lang")
        return `the portal asked for ${asked}, the page is in ${lang}`
    },
    async "voter-logout"(person) {
        await openVoting(person, "voter3")
        const token = await person.token()
        const end = new URL(`${SERVER}/realms/${VOTERS}/protocol/openid-connect/logout`)
        end.search = new URLSearchParams({
            client_id: "voting-portal",
            id_token_hint: token.id_token,
            post_logout_redirect_uri: `${VOTING}/tenant/${TENANT}/event/${EVENT}/login`,
        })
        await person.page.waitForTimeout(2000)
        await person.page.goto(end.href)
        await person.page.locator("input[name=username]").waitFor({timeout: 15000})
        await person.shot("after")
        return "through the address that the portal goes to, not its button"
    },
}

const wanted = process.argv.slice(2)
const browser = await chromium.launch()
let failures = 0
for (const [name, flow] of Object.entries(FLOWS)) {
    if (wanted.length && !wanted.includes(name)) continue
    const context = await browser.newContext({viewport: {width: 1280, height: 800}, locale: "en-US"})
    const person = new Person(name, context, await context.newPage())
    try {
        console.log(`PASS ${name}: ${(await flow(person)) ?? ""}`)
    } catch (error) {
        failures++
        await person.shot("failed").catch(() => {})
        console.log(`FAIL ${name}: ${error.message.split("\n")[0]}\n     at ${person.page.url().split("?")[0]}`)
    }
    for (const line of [...new Set(person.refused)]) console.log(`     ${line}`)
    const errors = person.answers.filter((answer) => answer.errors).map((answer) => `${answer.operation}: ${answer.errors}`)
    for (const line of new Set(errors)) console.log(`     GraphQL ${line}`)
    await context.close()
}
await browser.close()
process.exit(failures ? 1 : 0)
