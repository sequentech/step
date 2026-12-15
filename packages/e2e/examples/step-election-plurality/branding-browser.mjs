// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {checkBehaviour} from "./behaviour-controls.mjs"
import assert from "node:assert/strict"
import {readFile, writeFile} from "node:fs/promises"
import {readFileSync} from "node:fs"
import {chromium} from "playwright-core"
import {castThroughExpectedDialog} from "./cast-dialog-controls.mjs"
import {kioskEntry, checkBackControl, checkBallotControls, checkMarkingPolicy, checkStartControls, checkVisitOrders, chooseExpectedSlate, checkTwoContestReview, isElectionOrderCase, isLayoutCase, isSlateCase, isTwoContestCase, layoutLanguage, layoutViewport, openCouncilElectionInExpectedOrder, selectAcrossContestPages} from "./layout-controls.mjs"

const portal = "http://localhost:3000"
const issuer = "http://keycloak:8090"
const root = "/workspaces/step/packages/ui-essentials/public/"
const title = ".voting-screen .contest .candidate-item .candidate-title"
const header = "header.header-class"
const details = header + " .header-actions"
let stage = "Connect to the private browser"

async function logoIs(page, logo, file) {
    const src = await logo.getAttribute("src")
    let bytes
    if (src?.startsWith("data:")) {
        const comma = src.indexOf(",")
        assert(comma >= 0)
        bytes = src.slice(0, comma).endsWith(";base64")
            ? Buffer.from(src.slice(comma + 1), "base64")
            : Buffer.from(decodeURIComponent(src.slice(comma + 1)))
    } else {
        const url = new URL(src, page.url())
        assert.equal(url.origin, portal)
        const response = await page.request.get(url.href, {maxRedirects: 0})
        assert(response.ok())
        bytes = await response.body()
    }
    assert.equal(bytes.toString("utf8").trim(), (await readFile(root + file, "utf8")).trim())
}

function overlap(a, b) {
    return a && b && a.x < b.x + b.width && b.x < a.x + a.width
        && a.y < b.y + b.height && b.y < a.y + a.height
}

async function privateClip(page, element, avoid, scratch, name) {
    const url = new URL(page.url())
    assert.equal(url.origin, portal)
    assert(!/code=|state=|token|session_state|password/i.test(url.search + url.hash))
    assert.equal(await page.locator('input[type="password"]').count(), 0)
    assert.equal(await element.count(), 1)
    await element.scrollIntoViewIfNeeded()
    const box = await element.boundingBox()
    assert(box && box.width <= 1000 && box.height <= 200)
    const obstruction = page.locator(avoid).first()
    if (await obstruction.count()) assert(!overlap(box, await obstruction.boundingBox()))
    await element.screenshot({
        path: scratch + "/" + name + ".png", animations: "disabled", mask: [page.locator(details)],
    })
}

async function verifyBranding(page, name, scratch) {
    const loc = selector => page.locator(selector)
    const logo = loc(".header-logo").first()
    const alice = loc(title).filter({hasText: /^Alice$/})
    switch (name) {
        case "branding-event-logo":
            assert.equal(await logo.getAttribute("src"), "https://example.invalid/robot/event-logo.png")
            await privateClip(page, loc(".header-logo"), details, scratch, name)
            break
        case "branding-platform-logo":
        case "branding-blank-logo": {
            const hidden = name === "branding-blank-logo"
            await logoIs(page, logo, hidden ? "blank_logo.svg" : "Sequent_logo.svg")
            const display = await loc(".app-version").first().evaluate(node => getComputedStyle(node).display)
            assert.equal(display === "none", hidden)
            break
        }
        case "branding-page-title":
            assert.equal(await page.title(), "Robot Council Vote 2026")
            break
        case "branding-event-icon":
        case "branding-platform-icon":
        case "branding-blank-icon":
            assert.equal(await loc("link[rel=icon][data-page-branding]").first().getAttribute("href"), {
                "branding-event-icon": "https://example.invalid/robot/event-icon.png",
                "branding-platform-icon": "/favicon-96x96.png",
                "branding-blank-icon": "data:,",
            }[name])
            break
        case "branding-event-css":
        case "branding-default-css":
            assert.equal(await alice.evaluate(node => getComputedStyle(node).letterSpacing),
                name === "branding-event-css" ? "7px" : "0.15008px")
            if (name === "branding-event-css") await privateClip(page, alice, header, scratch, name)
            break
        default:
            throw Error("Unknown branding case")
    }
}

async function journey(scratch) {
    const {case: name, tenant, event, user} = JSON.parse(readFileSync(0, "utf8"))
    const uuid = /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/
    assert(uuid.test(tenant) && uuid.test(event) && /^e2e-[0-9a-f]{12}-a1$/.test(user))
    const browser = await chromium.connect("ws://voting-portal:3333/", {
        timeout: 30000,
        headers: {"x-playwright-launch-options": JSON.stringify({headless: true})},
    })
    try {
        const context = await browser.newContext({viewport: layoutViewport(name), locale: "en-US", acceptDownloads: true})
        // The fixture uses this reserved address only to inspect the rendered src/href.
        await context.route("https://example.invalid/**", r => r.abort())
        const page = await context.newPage()
        const loc = selector => page.locator(selector)
        page.setDefaultTimeout(30000)
        stage = "Sign in and open the live synthetic ballot"
        const kiosk = name === "K1a" || name === "K1b"
        await page.goto(portal + "/tenant/" + tenant + "/event/" + event + "/login?" + (kiosk ? "kiosk&" : "") + "lang=" + layoutLanguage(name))
        await loc("#kc-login").waitFor()
        const current = new URL(page.url())
        const realm = "/realms/tenant-" + tenant + "-event-" + event + "/"
        assert.equal(current.origin, issuer)
        assert(current.pathname.startsWith(realm))
        const action = new URL(await loc("#kc-form-login").getAttribute("action"), current)
        assert.equal(action.origin, issuer)
        assert.equal(action.pathname, realm + "login-actions/authenticate")
        await loc('input[name="username"]').fill(user)
        await loc('input[name="password"]').fill(user)
        await loc("#kc-login").click()
        if (kiosk) {
            const vote = await kioskEntry(page)
            if (name === "K1b") {
                await writeFile(scratch + "/brand-result.json", JSON.stringify({withheld:true}), {flag:"wx",mode:0o600})
                return
            }
            await vote.click()
        } else if (isElectionOrderCase(name)) {
            stage = "Verify both elections and select City council by its label"
            await openCouncilElectionInExpectedOrder(page, name)
        } else await loc(".election-item .click-to-vote-button").first().click()
        const start = loc(".start-voting-button")
        const next = loc(".voting-screen .next-button")
        const startVoting = async () => {
            await start.waitFor()
            const eligibility = loc(".security-confirmation-checkbox input[type=checkbox]")
            if (await eligibility.isVisible()) await eligibility.check()
            assert(await page.evaluate(() => window.isSecureContext))
            await start.click()
            await next.waitFor()
            if (isTwoContestCase(name)) await loc(".voting-screen .contest .contest-title-text").first().waitFor()
            else if (!isSlateCase(name)) await loc(title).filter({hasText: /^Alice$/}).waitFor({state: name === "P6c" ? "attached" : "visible"})
        }

        const behaviour=name.startsWith("BB")
        if(behaviour) {
            await startVoting()
            stage="Observe the actual vote policy and review"
            await checkBehaviour(page,name)
        } else if (isLayoutCase(name)) {
            stage = "Check the live start-screen controls before voting"
            await checkStartControls(page, name)
            await startVoting()
            stage = "Observe the live ballot layout at the configured stage"
            await checkBallotControls(page, name)
            await checkBackControl(page, name, startVoting)
            stage = "Check stable or shuffled order over eight real portal visits"
            await checkVisitOrders(page, name, startVoting)
            stage = "Check radio or cumulative marks"
            await checkMarkingPolicy(page, name)
        } else {
            await startVoting()
            stage = "Observe the event's expected branding in the real DOM"
            await verifyBranding(page, name, scratch)
        }

        stage = "Verify the ballot selection and download the challenge privately"
        const pair = name === "P18a" || name === "P18b"
        const marksAlreadySet = pair || name === "P19a" || name === "P19b"
        if(behaviour) { /* already in review */ } else if (isTwoContestCase(name)) {
            await selectAcrossContestPages(page, name)
        } else {
            if (isSlateCase(name)) await chooseExpectedSlate(page, name)
            else if (!marksAlreadySet) await loc(title).filter({hasText: /^Alice$/}).click()
            await next.click()
        }
        const review = ".review-screen"
        const audit = loc(".review-actions .actions-container .audit-button")
        await loc(review + " .hash-text").waitFor()
        if (isTwoContestCase(name)) await checkTwoContestReview(page, name)
        else if(!behaviour) assert.deepEqual((await loc(review + " .contest .candidate-item .candidate-title").allInnerTexts()).map(s => s.trim()).sort(), pair ? ["Alice", "Bob"] : [(marksAlreadySet || name === "S2") ? "Bob" : "Alice"])
        const ids = (await loc(review + " .hash-text").innerText()).toLowerCase().match(/\b[0-9a-f]{16,}\b/g)
        assert.equal(ids?.length, 1)
        if (kiosk) {
            const result = await castThroughExpectedDialog(page, "none", target => target.waitFor({timeout:90000}))
            const receipts = (await result.innerText()).toLowerCase().match(/\b[0-9a-f]{16,}\b/g)
            assert.deepEqual(receipts, ids)
            await writeFile(scratch + "/brand-result.json", JSON.stringify({received:receipts[0]}), {flag:"wx",mode:0o600})
            return
        }
        if (await audit.count()) {
            await audit.click()
        } else {
            assert(isLayoutCase(name))
            await loc(review + " .hash-help-button").click()
            await loc(".review-ballot-id-help-dialog .audit-button").click()
        }
        await loc(".audit-ballot-dialog .ok-button").click()
        const button = loc(".audit-screen .download-auditable-ballot-button")
        await button.waitFor()
        const [download] = await Promise.all([page.waitForEvent("download"), button.click()])
        await download.saveAs(scratch + "/branding-challenge.json")
        await writeFile(scratch + "/brand-result.json", JSON.stringify({challenged: ids[0]}), {flag: "wx", mode: 0o600})
    } finally {
        await browser.close()
    }
}

try {
    await journey(process.argv[2])
} catch {
    // Never send screenshot bytes, credential-bearing URLs, ids, or raw browser traces.
    console.error("Voting Portal browser check failed: " + stage)
    process.exitCode = 1
}
